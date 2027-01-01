//! Explicit, host-driven adapter lifecycle. No network work occurs while staging.
//! The host connects the staged adapter, then publishes it with the matching ticket.
use super::{
    platform_adapter::{PlatformAdapter, PlatformSettings},
    platform_env::PublicEnv,
    platform_registry::PlatformRegistry,
    run_adapters_recovery::{AdapterKey, Claims, RecoveryQueue, ResourceClaim},
};
use std::collections::BTreeMap;
pub fn supervised_backoff(attempt: u32) -> u32 {
    (1u32 << attempt.min(6)).min(60)
}
fn timeout(env: &PublicEnv, key: &str, default: f64) -> f64 {
    env.get(key)
        .and_then(|s| s.trim().parse::<f64>().ok())
        .filter(|n| n.is_finite())
        .map(|n| n.max(0.0))
        .unwrap_or(default)
}
pub fn adapter_disconnect_timeout_secs(env: &PublicEnv) -> f64 {
    timeout(
        env,
        "AMATERAS_GATEWAY_ADAPTER_DISCONNECT_TIMEOUT",
        super::run::ADAPTER_DISCONNECT_TIMEOUT_SECS_DEFAULT,
    )
}
pub fn platform_connect_timeout_secs(env: &PublicEnv) -> f64 {
    connect_timeout_for(env, "", false)
}

/// Cold start must not spend the entire Telegram reconnect budget.
pub fn connect_timeout_for(env: &PublicEnv, platform: &str, initial: bool) -> f64 {
    use super::run::{
        PLATFORM_CONNECT_TIMEOUT_SECS_DEFAULT, TELEGRAM_CONNECT_TIMEOUT_SECS_DEFAULT,
        TELEGRAM_INITIAL_CONNECT_TIMEOUT_SECS_DEFAULT,
    };
    let default = match (platform, initial) {
        ("telegram", true) => TELEGRAM_INITIAL_CONNECT_TIMEOUT_SECS_DEFAULT,
        ("telegram", false) => TELEGRAM_CONNECT_TIMEOUT_SECS_DEFAULT,
        _ => PLATFORM_CONNECT_TIMEOUT_SECS_DEFAULT,
    };
    timeout(env, "AMATERAS_GATEWAY_PLATFORM_CONNECT_TIMEOUT", default)
}

pub fn boot_step_timeout(env: &PublicEnv, platform: &str) -> f64 {
    connect_timeout_for(env, platform, true) + SYSTEMD_BOOT_STEP_MARGIN_SECS
}
#[derive(Clone, PartialEq, Eq)]
pub struct Ticket {
    key: AdapterKey,
    generation: u64,
}
impl Ticket {
    pub fn key(&self) -> &AdapterKey {
        &self.key
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
}
struct Slot {
    generation: u64,
    claims: Claims,
    live: Option<Box<dyn PlatformAdapter>>,
    deadline: f64,
}
pub struct Prepared {
    ticket: Ticket,
    pub adapter: Box<dyn PlatformAdapter>,
    pub reconnect: bool,
}
impl Prepared {
    pub fn ticket(&self) -> &Ticket {
        &self.ticket
    }
}
#[derive(Default)]
pub struct AdapterLifecycle {
    generation: u64,
    slots: BTreeMap<AdapterKey, Slot>,
    owners: BTreeMap<ResourceClaim, AdapterKey>,
    recovery: RecoveryQueue,
}
impl AdapterLifecycle {
    pub fn recovery(&self) -> &RecoveryQueue {
        &self.recovery
    }
    pub fn recovery_mut(&mut self) -> &mut RecoveryQueue {
        &mut self.recovery
    }
    pub fn is_live(&self, key: &AdapterKey) -> bool {
        self.slots.get(key).is_some_and(|s| s.live.is_some())
    }
    pub fn active(&mut self, ticket: &Ticket) -> Option<&mut Box<dyn PlatformAdapter>> {
        self.slots
            .get_mut(&ticket.key)
            .filter(|s| s.generation == ticket.generation)?
            .live
            .as_mut()
    }
    pub fn tickets(&self) -> Vec<Ticket> {
        self.slots
            .iter()
            .map(|(key, s)| Ticket {
                key: key.clone(),
                generation: s.generation,
            })
            .collect()
    }
    pub fn expired(&self, now: f64) -> Vec<Ticket> {
        self.tickets()
            .into_iter()
            .filter(|t| {
                let s = &self.slots[&t.key];
                s.live.is_none() && now >= s.deadline
            })
            .collect()
    }
    pub fn prepare(
        &mut self,
        key: AdapterKey,
        settings: &PlatformSettings,
        registry: &PlatformRegistry,
        claims: Claims,
        env: &PublicEnv,
        now: f64,
    ) -> Result<Prepared, &'static str> {
        if !settings.enabled || !now.is_finite() || self.slots.contains_key(&key) {
            return Err("invalid adapter start");
        }
        let reconnect = self.recovery.get(&key).is_some();
        if self
            .recovery
            .get(&key)
            .is_some_and(|r| r.paused || r.next_retry > now)
        {
            return Err("retry deferred");
        }
        if claims.is_empty()
            || claims.iter().any(|claim| {
                self.owners.contains_key(claim)
                    || matches!(claim,ResourceClaim::Listener(s) if s.trim().is_empty())
            })
        {
            return Err("invalid or duplicate resource claim");
        }
        let entry = registry
            .get(Some(key.profile()), key.platform())
            .ok_or("adapter_unavailable")?;
        if !entry.deps_present || entry.validate_config.is_some_and(|f| !f(settings)) {
            return Err("adapter requirements unmet");
        }
        let factory = entry
            .factory
            .as_ref()
            .filter(|f| f.name == key.platform())
            .ok_or("adapter_unavailable")?;
        let generation = self
            .generation
            .checked_add(1)
            .ok_or("generation exhausted")?;
        let deadline = now + connect_timeout_for(env, key.platform(), !reconnect);
        if !deadline.is_finite() {
            return Err("invalid deadline");
        }
        let adapter = (factory.create)(settings).map_err(|_| "adapter construction failed")?;
        self.generation = generation;
        for claim in &claims {
            self.owners.insert(claim.clone(), key.clone());
        }
        self.slots.insert(
            key.clone(),
            Slot {
                generation,
                claims,
                live: None,
                deadline,
            },
        );
        self.recovery.pause(&key, true);
        Ok(Prepared {
            ticket: Ticket { key, generation },
            adapter,
            reconnect,
        })
    }
    /// On failure the host retains the object for teardown. Do not release
    /// the resource claims until the outstanding connect has actually stopped.
    pub fn publish_connected(&mut self, prepared: Prepared, now: f64) -> Result<Ticket, Prepared> {
        let Some(slot) = self.slots.get_mut(&prepared.ticket.key) else {
            return Err(prepared);
        };
        if slot.generation != prepared.ticket.generation
            || slot.live.is_some()
            || !now.is_finite()
            || now >= slot.deadline
        {
            return Err(prepared);
        }
        self.recovery.connected(&prepared.ticket.key);
        slot.live = Some(prepared.adapter);
        Ok(prepared.ticket)
    }
    /// Call only after host teardown, including cancellation of pending connections.
    pub fn stopped(
        &mut self,
        ticket: &Ticket,
        failure: Option<(&str, bool, f64)>,
    ) -> Result<Option<f64>, &'static str> {
        if self
            .slots
            .get(&ticket.key)
            .is_none_or(|slot| slot.generation != ticket.generation)
        {
            return Err("stale adapter");
        }
        let slot = self.slots.remove(&ticket.key).ok_or("missing adapter")?;
        for claim in slot.claims {
            self.owners.remove(&claim);
        }
        if let Some((code, retryable, now)) = failure {
            self.recovery.pause(&ticket.key, false);
            self.recovery
                .schedule(&ticket.key, now, code, retryable)
                .map(Some)
        } else {
            self.recovery.forget(&ticket.key);
            Ok(None)
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        attempts => 0,
        attention_flagged,
        deferred_install,
        hot_start,
        paused,
        predecessor,
    }
}

pub const SYSTEMD_BOOT_STEP_MARGIN_SECS: f64 = 30.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Ctx {
        event_name,
    }
}

crate::native::inputs::required! {
    Info {
        attempts,
        config,
        next_retry,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Info {
        paused_or_deferred_install ["paused", "deferred_install"],
    }
}

crate::native::inputs::assign! {
    Info {
        set_attempts ["attempts"],
        set_attention_flagged ["attention_flagged"] => true,
        set_next_retry ["next_retry"],
    }
}

crate::native::inputs::checks! {
    Info {
        hot_start_is_not_null ["hot_start"] ne => null,
    }
}
