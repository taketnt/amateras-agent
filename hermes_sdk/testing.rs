//! Offline host for SDK consumers. Returned service borrows cannot outlive the host.
use super::services::*;
use serde_json::{json, Value};
use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    path::PathBuf,
};

fn valid(key: &str, extra: &[u8]) -> bool {
    key.len() <= 128
        && key
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
}
fn segments(key: &str) -> ServiceResult<Vec<&str>> {
    let parts: Vec<_> = key.split('.').collect();
    if matches!(
        parts[0].to_ascii_lowercase().as_str(),
        "model" | "plugins" | "security" | "settings"
    ) || !parts.iter().all(|s| valid(s, b"_-"))
    {
        return Err("invalid relative key");
    }
    Ok(parts)
}
#[derive(Default)]
pub struct FakeSettings(Value);
impl SettingsService for FakeSettings {
    fn get(&self, key: &str, default: &Value) -> ServiceResult {
        let mut node = &self.0;
        for part in segments(key)? {
            let Some(next) = node.get(part) else {
                return Ok(default.clone());
            };
            node = next;
        }
        Ok(node.clone())
    }
    fn set(&mut self, key: &str, value: &Value) -> ServiceResult<()> {
        let mut node = &mut self.0;
        for part in segments(key)? {
            if !node.is_object() {
                *node = json!({});
            }
            node = &mut node[part];
        }
        *node = value.clone();
        Ok(())
    }
}
#[derive(Default)]
pub struct FakeState(BTreeMap<String, Value>);
fn state_key(key: &str) -> ServiceResult<&str> {
    if valid(key, b"_.:-") && !key.contains("..") {
        Ok(key)
    } else {
        Err("invalid plugin state key")
    }
}
impl StateService for FakeState {
    fn get(&self, key: &str, default: &Value) -> ServiceResult {
        Ok(self.0.get(state_key(key)?).unwrap_or(default).clone())
    }
    fn set(&mut self, key: &str, value: &Value) -> ServiceResult<()> {
        self.0.insert(state_key(key)?.into(), value.clone());
        Ok(())
    }
    fn delete(&mut self, key: &str) -> ServiceResult<()> {
        self.0.remove(state_key(key)?);
        Ok(())
    }
}
#[derive(Default)]
pub struct FakeEvents {
    pub emitted: Vec<(String, Value)>,
}
impl EventService for FakeEvents {
    fn emit(&mut self, event: &str, payload: &Value) -> ServiceResult<bool> {
        if event.len() > 128
            || !event.split('.').all(|s| {
                !s.is_empty()
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
            })
            || !(payload.is_null() || payload.is_object())
        {
            return Err("invalid plugin event");
        }
        self.emitted.push((
            event.into(),
            if payload.is_null() {
                json!({})
            } else {
                payload.clone()
            },
        ));
        Ok(true)
    }
}
#[derive(Default)]
pub struct FakeSession {
    pub session_id: String,
    pub key: String,
    pub origin: Option<SessionOrigin>,
    pub viewers: Vec<ClientPresence>,
    pub answers: RefCell<VecDeque<String>>,
    pub questions: RefCell<Vec<String>>,
    pub posted: RefCell<Vec<String>>,
}
impl SessionService for FakeSession {
    fn session_id(&self) -> &str {
        &self.session_id
    }
    fn key(&self) -> &str {
        &self.key
    }
    fn origin(&self) -> Option<SessionOrigin> {
        self.origin.clone()
    }
    fn viewers(&self) -> Vec<ClientPresence> {
        self.viewers.clone()
    }
    fn ask(&self, title: &str, choices: &[Choice]) -> Option<String> {
        self.questions.borrow_mut().push(title.into());
        self.answers
            .borrow_mut()
            .pop_front()
            .filter(|answer| choices.is_empty() || choices.iter().any(|c| c.value == *answer))
    }
    fn post(&self, text: &str) -> ServiceResult {
        self.posted.borrow_mut().push(text.into());
        Ok(json!({"message_id":self.posted.borrow().len().to_string()}))
    }
}
#[derive(Default)]
pub struct FakeTools {
    pub expected: VecDeque<(String, Value, Value)>,
}
impl ToolsService for FakeTools {
    fn call(&mut self, name: &str, args: &Value) -> ServiceResult {
        if self
            .expected
            .front()
            .is_some_and(|(n, a, _)| n == name && a == args)
        {
            self.expected
                .pop_front()
                .map(|(_, _, r)| r)
                .ok_or("missing fixture")
        } else {
            Err("unexpected tool invocation")
        }
    }
}
#[derive(Default)]
pub struct FakeServices {
    pub settings: FakeSettings,
    pub state: FakeState,
    pub events: FakeEvents,
    pub session: FakeSession,
    pub tools: FakeTools,
    pub profiles: Profiles,
    pub directory: PathBuf,
    pub skills: Vec<SkillInfo>,
}
impl FakeServices {
    pub fn to_services(&mut self) -> Services<'_> {
        Services {
            session: &self.session,
            settings: &mut self.settings,
            state: &mut self.state,
            events: &mut self.events,
            tools: &mut self.tools,
            mcp: None,
            profiles: &self.profiles,
            role: ProcessRole::Worker,
            skills: &self.skills,
            directory: &self.directory,
            redact: &|_: &str| "[redacted]".to_owned(),
        }
    }
}
#[derive(Default)]
pub struct TestHost {
    services: Option<FakeServices>,
    interrupt_after: usize,
    waits: usize,
}
impl TestHost {
    pub fn new(services: FakeServices, interrupt_after: usize) -> Self {
        Self {
            services: Some(services),
            interrupt_after,
            waits: 0,
        }
    }
    pub fn services(&mut self) -> ServiceResult<Services<'_>> {
        Ok(self.services.as_mut().ok_or("host disposed")?.to_services())
    }
    pub fn wait(&mut self) -> ServiceResult<bool> {
        if self.services.is_none() {
            return Err("host disposed");
        }
        self.waits = self.waits.saturating_add(1);
        Ok(self.interrupt_after > 0 && self.waits >= self.interrupt_after)
    }
    pub fn dispose(&mut self) -> Option<FakeServices> {
        self.services.take()
    }
}

crate::native::patterns::compiled!(
    PROXY_HOST_PATTERN,
    r#"\A(?:[\w.-]+|[0-9a-f:.]+(%[\w.-]+)?)\z"#
);

crate::native::patterns::compiled!(
    BARE_PROXY_PATTERN,
    r#"\A(?:([A-Za-z][A-Za-z0-9+.-]*)://(\[[^\]]*\]|[^:/@?#\[\]]*)(?::([0-9]{1,5}))?/*)\z"#
);
