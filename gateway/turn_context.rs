//! Per-turn state shared by the claim owner, progress callbacks and worker.
use super::{
    session_contract::{AuthorityRefusal, SessionResult},
    session_events::SessionEvents,
    session_finite::FiniteTurn,
    turn_executor::{ExecutorError, Task},
    turn_lease::{SessionTurnLeaseRegistry, TurnLeaseToken},
    turn_setup_io::{GatewayPool, GatewayPools},
    turn_thread_reset::on_turn_exit,
};
use crate::persistence::authority::admissions::{AdmissionRecord, AdmissionStatus};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};

pub const LONG_TOOL_THRESHOLD: Duration = Duration::from_secs(30);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnAbandoned;
pub fn turn_abandoned(ctx: &TurnContext) -> bool {
    ctx.abandoned.load(Ordering::Acquire)
}
pub type StatusAdapter = Arc<dyn Fn(&str, &Value) -> SessionResult<()> + Send + Sync>;
pub type AdapterResolver = Arc<dyn Fn() -> Option<StatusAdapter> + Send + Sync>;
pub type GenerationCheck = Arc<dyn Fn(&str, i64, i64) -> bool + Send + Sync>;
pub struct Progress {
    pub last_progress_msg: Option<String>,
    pub last_tool: Option<String>,
    pub repeat_count: usize,
    pub last_was_terminal_block: bool,
    pub long_tool_hint_fired: bool,
    pub cleanup_msg_ids: Vec<String>,
    pub outstanding: BTreeSet<String>,
    last_activity: Instant,
}
impl Default for Progress {
    fn default() -> Self {
        Self {
            last_progress_msg: None,
            last_tool: None,
            repeat_count: 0,
            last_was_terminal_block: false,
            long_tool_hint_fired: false,
            cleanup_msg_ids: vec![],
            outstanding: BTreeSet::new(),
            last_activity: Instant::now(),
        }
    }
}
impl Progress {
    pub fn note_activity(&mut self) {
        self.last_activity = Instant::now();
        self.long_tool_hint_fired = false
    }
    pub fn should_show_long_tool_hint(&mut self) -> bool {
        if self.outstanding.is_empty()
            || self.long_tool_hint_fired
            || self.last_activity.elapsed() < LONG_TOOL_THRESHOLD
        {
            return false;
        }
        self.long_tool_hint_fired = true;
        true
    }
    pub fn idle_seconds(&self) -> f64 {
        self.last_activity.elapsed().as_secs_f64()
    }
}
pub struct TurnContext {
    pub source: Value,
    pub reply_expected: Option<bool>,
    pub scheduled_heartbeat: bool,
    pub live_status_mode: String,
    pub thinking_enabled: bool,
    pub progress_mode: String,
    pub progress_grouping: String,
    pub tool_progress_enabled: bool,
    pub progress: Mutex<Progress>,
    pub message: Mutex<String>,
    pub history: Vec<Value>,
    pub context_prompt: Option<String>,
    pub channel_prompt: Option<String>,
    pub user_config: Value,
    pub enabled_toolsets: Vec<String>,
    pub disabled_toolsets: Vec<String>,
    pub process_task_id: String,
    pub process_baseline: BTreeSet<String>,
    pub interrupt_depth: usize,
    pub mute_notification_reply: bool,
    pub voice_turn: bool,
    pub voice_consult_turn: bool,
    pub voice_consult_silent: bool,
    pub log_mode_enabled: bool,
    pub interim_assistant_messages_enabled: bool,
    pub native_slack_task_cards: bool,
    pub result: Mutex<Option<Value>>,
    session_key: String,
    session_id: String,
    admission_id: String,
    epoch: i64,
    generation: i64,
    payload: Value,
    abandoned: AtomicBool,
    current: GenerationCheck,
    pinned: Option<StatusAdapter>,
    resolve: Option<AdapterResolver>,
}
impl TurnContext {
    pub fn from_claim(
        row: &AdmissionRecord,
        epoch: i64,
        session_key: &str,
        source: Value,
        compiled: &Value,
        current: GenerationCheck,
    ) -> SessionResult<Self> {
        let generation = row
            .generation
            .filter(|n| *n > 0)
            .ok_or_else(|| AuthorityRefusal::new("stale_generation"))?;
        if epoch < 1
            || row.owner_epoch != Some(epoch)
            || row.status != AdmissionStatus::Started
            || row.target_session_id.is_empty()
            || session_key.is_empty()
            || row.admission_id.is_empty()
            || !current(&row.target_session_id, epoch, generation)
        {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        let message = compiled["text"]
            .as_str()
            .ok_or_else(|| AuthorityRefusal::new("invalid_params"))?;
        Ok(Self {
            session_key: session_key.into(),
            session_id: row.target_session_id.clone(),
            admission_id: row.admission_id.clone(),
            epoch,
            generation,
            payload: compiled.clone(),
            abandoned: AtomicBool::new(false),
            current,
            pinned: None,
            resolve: None,
            source,
            reply_expected: None,
            scheduled_heartbeat: false,
            live_status_mode: "off".into(),
            thinking_enabled: false,
            progress_mode: "off".into(),
            progress_grouping: "grouped".into(),
            tool_progress_enabled: false,
            progress: Mutex::default(),
            message: Mutex::new(message.into()),
            history: vec![],
            context_prompt: None,
            channel_prompt: None,
            user_config: json!({}),
            enabled_toolsets: vec![],
            disabled_toolsets: vec![],
            process_task_id: row.admission_id.clone(),
            process_baseline: BTreeSet::new(),
            interrupt_depth: 0,
            mute_notification_reply: false,
            voice_turn: compiled["surface_v1"]["voice_turn"] == true,
            voice_consult_turn: false,
            voice_consult_silent: false,
            log_mode_enabled: false,
            interim_assistant_messages_enabled: false,
            native_slack_task_cards: false,
            result: Mutex::default(),
        })
    }
    pub fn generation(&self) -> i64 {
        self.generation
    }
    pub fn session_id(&self) -> &str {
        &self.session_id
    }
    pub fn session_key(&self) -> &str {
        &self.session_key
    }
    pub fn payload(&self) -> &Value {
        &self.payload
    }
    pub fn abandon(&self) {
        self.abandoned.store(true, Ordering::Release)
    }
    pub fn still_current(&self) -> bool {
        !turn_abandoned(self) && (self.current)(&self.session_id, self.epoch, self.generation)
    }
    pub fn bind_status_adapter(&mut self, resolve: AdapterResolver) {
        self.pinned = resolve();
        self.resolve = Some(resolve)
    }
    pub fn status_adapter(&self) -> Option<StatusAdapter> {
        self.resolve
            .as_ref()
            .and_then(|f| f())
            .or_else(|| self.pinned.clone())
    }
    pub fn status(&self, kind: &str, payload: &Value) -> SessionResult<()> {
        if !self.still_current() {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        let adapter = self
            .status_adapter()
            .ok_or_else(|| AuthorityRefusal::new("runtime_draining"))?;
        adapter(kind, payload)
    }
    pub fn bind_stream(&self, events: &mut SessionEvents) -> Result<(), TurnAbandoned> {
        if !self.still_current() {
            return Err(TurnAbandoned);
        }
        events.set_turn(self.generation as u64, &self.admission_id);
        Ok(())
    }
    pub fn publish(
        &self,
        events: &mut SessionEvents,
        kind: &str,
        payload: &Value,
        now: f64,
    ) -> SessionResult<Value> {
        let generation = self.generation as u64;
        if !self.still_current()
            || events.turn_wire_id(generation) != Some(self.admission_id.as_str())
        {
            return Err(AuthorityRefusal::new("stale_generation"));
        }
        let execution = json!({"authority_epoch":self.epoch,"execution_generation":generation});
        let event = events
            .publish(&self.session_id, payload, kind, &execution)
            .map_err(AuthorityRefusal::new)?;
        events.note_progress(generation, kind, payload, now);
        if let Ok(mut progress) = self.progress.lock() {
            progress.note_activity();
            if let Some(id) = payload["tool_call_id"].as_str().filter(|s| !s.is_empty()) {
                match kind {
                    "tool.start" => {
                        progress.outstanding.insert(id.into());
                        let name = payload["name"].as_str().unwrap_or_default();
                        progress.repeat_count = if progress.last_tool.as_deref() == Some(name) {
                            progress.repeat_count.saturating_add(1)
                        } else {
                            1
                        };
                        progress.last_tool = Some(name.into())
                    }
                    "tool.complete" | "tool.end" => {
                        progress.outstanding.remove(id);
                    }
                    _ => {}
                }
            }
        }
        Ok(event)
    }
    /// Hold the token through the host's final transcript flush. The body can
    /// rebind it before writing a compression continuation.
    pub fn dispatch<T: Send + 'static>(
        self: Arc<Self>,
        pools: &GatewayPools,
        registry: SessionTurnLeaseRegistry,
        timeout: Option<Duration>,
        work: impl FnOnce(&Self, &mut TurnLeaseToken, &FiniteTurn) -> T + Send + 'static,
    ) -> Result<Task<SessionResult<T>>, ExecutorError> {
        pools.run_pool_io(GatewayPool::Turn,move||{
            if !self.still_current(){return Err(AuthorityRefusal::new("stale_generation"))}
            let mut lease=registry.acquire(&self.session_id,&self.session_key,self.generation as u64,timeout)
                .map_err(|_|AuthorityRefusal::new("session_busy"))?.ok_or_else(||AuthorityRefusal::new("invalid_params"))?;
            if !self.still_current(){return Err(AuthorityRefusal::new("stale_generation"))}
            let context=self.clone();
            on_turn_exit(move||{context.abandon();true});
            let row=json!({"payload":self.payload,"admission_id":self.admission_id,"generation":self.generation});
            Ok(super::session_finite::execute_finite_admission(&row,|finite,_|work(&self,&mut lease,finite)))
        })
    }
}

crate::native::failure::named! {
    TurnAbandoned: ["Exception"],
}
