//! Typed platform bindings. Registration never connects or creates an adapter.
use super::{
    platform_entry::{platform_entry, seed},
    services::Services,
};
use crate::gateway::{
    platform_adapter::{
        platform_settings, ButtonPress, CreateAdapter, Outbound, PlatformSettings, Receipt,
        RouteRequest, RouteResponse,
    },
    platform_registry::PlatformRegistry,
    webhook_targets::is_known_platform,
};
use serde_json::Value;
use std::collections::BTreeSet;

type Result<T> = std::result::Result<T, String>;
pub type Predicate = fn(Services<'_>, &PlatformSettings) -> Result<bool>;
pub type Parse = fn(&str) -> Result<Option<(String, Option<String>)>>;
pub type SendMessage = fn(Services<'_>, &Outbound, &PlatformSettings) -> Result<Receipt>;

#[derive(Default)]
pub struct Callbacks {
    pub configured: Option<fn(&PlatformSettings) -> bool>,
    pub seed: Option<fn(Services<'_>) -> Result<Value>>,
    pub standalone_send: Option<SendMessage>,
    pub parse_target: Option<Parse>,
    pub target_ref_syntax: Option<Parse>,
    pub binds_port: Option<fn(&PlatformSettings) -> bool>,
    pub config_connected: Option<Predicate>,
    pub setup: Option<fn(Services<'_>) -> Result<()>>,
}

pub struct Platform {
    pub spec: Value,
    pub create: CreateAdapter,
    pub available: Predicate,
    pub callbacks: Callbacks,
}

pub enum Endpoint {
    Button {
        prefix: String,
        press: fn(Services<'_>, &ButtonPress) -> Result<Option<String>>,
    },
    Route {
        method: String,
        path: String,
        handle: fn(Services<'_>, &RouteRequest) -> Result<RouteResponse>,
    },
}

pub trait AuthorizedHost {
    fn allows_registration(&self, profile: &str, spec: &Value) -> bool;
    fn allows_send(&self, profile: &str, platform: &str, message: &Outbound) -> bool;
    fn allows_setup(&self, profile: &str, platform: &str) -> bool;
    fn allows_press(&self, profile: &str, press: &ButtonPress) -> bool;
    fn allows_route(&self, profile: &str, platform: &str, request: &RouteRequest) -> bool;
}

pub struct Binding<'a> {
    services: Services<'a>,
    profile: &'a str,
    platform: &'a Platform,
    host: &'a dyn AuthorizedHost,
    name: &'a str,
    settings: PlatformSettings,
    available: bool,
}

pub fn bind_platform<'a>(
    registry: &mut PlatformRegistry,
    services: Services<'a>,
    profile: &'a str,
    host: &'a dyn AuthorizedHost,
    platform: &'a Platform,
    manifest: &Value,
    config: &Value,
) -> Result<Binding<'a>> {
    services.ensure_active()?;
    let name = platform.spec["name"]
        .as_str()
        .filter(|n| is_known_platform(n))
        .ok_or("unsupported platform")?;
    if profile.trim().is_empty() || !host.allows_registration(profile, &platform.spec) {
        return Err("platform registration denied".into());
    }
    let settings = platform_settings(config);
    let mut entry = platform_entry(
        &platform.spec,
        manifest,
        platform.create,
        false,
        platform.callbacks.configured,
        platform.callbacks.standalone_send.is_some(),
    )?;
    let available = (platform.available)(services, &settings)?;
    services.ensure_active()?;
    entry.deps_present = available;
    registry.note_activation_env(name, entry.required_env());
    registry.register(Some(profile), entry)?;
    Ok(Binding {
        services,
        profile,
        platform,
        host,
        name,
        settings,
        available,
    })
}

impl Binding<'_> {
    fn check(&self) -> Result<()> {
        self.services.ensure_active()?;
        if !self.available || !self.settings.enabled {
            return Err("platform disabled or unavailable".into());
        }
        Ok(())
    }

    pub fn config_connected(&self) -> bool {
        self.services.ensure_active().is_ok()
            && self
                .platform
                .callbacks
                .config_connected
                .is_some_and(|f| f(self.services, &self.settings).unwrap_or(false))
            && self.services.ensure_active().is_ok()
    }

    pub fn seed(&self, public_env: impl Fn(&str) -> Option<String>) -> Result<Option<Value>> {
        self.services.ensure_active()?;
        let initial = self
            .platform
            .callbacks
            .seed
            .map(|f| f(self.services))
            .transpose()?;
        self.services.ensure_active()?;
        let key = self.platform.spec["home_channel_env"]
            .as_str()
            .unwrap_or_default();
        seed(key, initial, public_env)
    }

    pub fn setup(&self) -> Result<()> {
        self.services.ensure_active()?;
        if !self.host.allows_setup(self.profile, self.name) {
            return Err("setup denied".into());
        }
        self.platform.callbacks.setup.ok_or("no setup")?(self.services)
    }

    pub fn standalone_send(&self, message: &Outbound) -> Result<Receipt> {
        self.check()?;
        if message.chat_id.trim().is_empty()
            || !self.host.allows_send(self.profile, self.name, message)
        {
            return Err("send denied".into());
        }
        let send = self
            .platform
            .callbacks
            .standalone_send
            .ok_or("standalone delivery unavailable")?;
        self.services.ensure_active()?;
        send(self.services, message, &self.settings)
    }

    pub fn button(&self, endpoint: &Endpoint, tap: &ButtonPress) -> Result<Option<String>> {
        self.check()?;
        let Endpoint::Button { prefix, press } = endpoint else {
            return Err("not a button".into());
        };
        if tap.platform != self.name
            || prefix.is_empty()
            || !tap.payload.starts_with(prefix.as_str())
            || !self.host.allows_press(self.profile, tap)
        {
            return Err("button denied".into());
        }
        self.services.ensure_active()?;
        press(self.services, tap)
    }

    pub fn route(&self, endpoint: &Endpoint, request: &RouteRequest) -> Result<RouteResponse> {
        self.check()?;
        let Endpoint::Route {
            method,
            path,
            handle,
        } = endpoint
        else {
            return Err("not an HTTP route".into());
        };
        if request.method != *method
            || request.path != *path
            || !self.host.allows_route(self.profile, self.name, request)
        {
            return Err("route denied".into());
        }
        self.services.ensure_active()?;
        handle(self.services, request)
    }
}

pub fn bind_endpoints(endpoints: &[Endpoint]) -> Result<Vec<&Endpoint>> {
    let mut seen = BTreeSet::new();
    for endpoint in endpoints {
        let key = match endpoint {
            Endpoint::Button { prefix, .. } if !prefix.is_empty() => ("", prefix.as_str()),
            Endpoint::Route { method, path, .. }
                if !method.is_empty()
                    && method.bytes().all(|c| c.is_ascii_uppercase())
                    && path.starts_with('/')
                    && !path.contains(char::is_control) =>
            {
                (method.as_str(), path.as_str())
            }
            _ => return Err("invalid endpoint".into()),
        };
        if !seen.insert(key) {
            return Err("duplicate endpoint".into());
        }
    }
    Ok(endpoints.iter().collect())
}

crate::native::patterns::compiled!(
    SETTINGS_NAME_PATTERN,
    r#"\A(?:(?:\w+\.)*PlatformSettings)\z"#
);

crate::native::patterns::compiled!(OPTIONAL_PATTERN, r#"\A(?:(?:\w+\.)*Optional\[(.+)\])\z"#);

crate::native::inputs::assign! {
    Found {
        set_binds_port ["binds_port"],
        set_config_connected ["config_connected"],
        set_configured ["configured"],
        set_parse_target ["parse_target"],
        set_seed ["seed"],
        set_setup ["setup"],
        set_standalone_send ["standalone_send"],
        set_target_ref_syntax ["target_ref_syntax"],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reject_empty_or_duplicate_endpoints_without_running_callbacks() {
        let button = |s: &str| Endpoint::Button {
            prefix: s.to_string(),
            press: |_, _| panic!("unexpected dispatch"),
        };
        assert!(bind_endpoints(&[button("")]).is_err());
        assert!(bind_endpoints(&[button("x"), button("x")]).is_err());
        assert!(bind_endpoints(&[button("x"), button("y")]).is_ok());
    }
}
