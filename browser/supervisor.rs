//! Per-task observation of isolated browser sessions supplied by the local host.
use super::{supervisor_dialogs::Dialogs, supervisor_frames::Frames};
use serde_json::Value;
use std::{collections::BTreeMap, sync::Arc};
pub const MAX_POST_ATTACH_RECONNECT_FAILURES: usize = 5;
pub struct Supervisor {
    pub(super) identity: Arc<()>,
    pub(super) page: String,
    pub(super) frames: Frames,
    pub dialogs: Dialogs,
    failures: usize,
    active: bool,
}
impl Supervisor {
    pub fn active(&self) -> bool {
        self.active
    }
    pub fn session(&self) -> Option<&str> {
        self.active.then_some(self.page.as_str())
    }
    pub fn snapshot(&self) -> Value {
        let mut v = self.dialogs.snapshot();
        v["frame_tree"] = self.frames.tree();
        v
    }
    pub fn event(
        &mut self,
        method: &str,
        session: &str,
        params: &Value,
        now: u64,
        filter: impl Fn(&str) -> String,
    ) -> bool {
        if !self.active || session.is_empty() {
            return false;
        }
        match method {
            "Page.javascriptDialogOpening" => {
                self.dialogs.open(session, params, now, filter).is_some()
            }
            "Page.javascriptDialogClosed" => self.dialogs.closed(session, now),
            _ => self.frames.event(method, params, session, filter).is_some(),
        }
    }
}
#[derive(Default)]
pub struct SupervisorRegistry {
    tasks: BTreeMap<String, Supervisor>,
}
impl SupervisorRegistry {
    pub fn get(&self, task: &str) -> Option<&Supervisor> {
        self.tasks.get(task)
    }
    pub fn get_mut(&mut self, task: &str) -> Option<&mut Supervisor> {
        self.tasks.get_mut(task)
    }
    /// Record a host-confirmed attachment. This never connects to a browser.
    pub fn attached(&mut self, task: &str, page: &str) -> bool {
        if task.trim().is_empty() || page.trim().is_empty() {
            return false;
        }
        self.tasks.insert(
            task.into(),
            Supervisor {
                identity: Arc::new(()),
                page: page.into(),
                frames: Frames::default(),
                dialogs: Dialogs::default(),
                failures: 0,
                active: true,
            },
        );
        true
    }
    pub fn failed(&mut self, task: &str) -> bool {
        let Some(s) = self.tasks.get_mut(task) else {
            return false;
        };
        s.active = false;
        s.failures += 1;
        if s.failures >= MAX_POST_ATTACH_RECONNECT_FAILURES {
            self.stop(task);
            return false;
        }
        true
    }
    pub fn stop(&mut self, task: &str) -> bool {
        self.tasks.remove(task).is_some()
    }
    pub fn stop_all(&mut self) {
        self.tasks.clear();
    }
}

crate::native::inputs::fields! {
    Msg {
        method,
        params => {},
        session_id ["sessionId"],
    }
    Response {
        error,
        result => {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ExceptionDetails {
        exception || {},
        text || "JavaScript exception",
    }
    ResultPayload {
        exception_details ["exceptionDetails"],
        result => {},
    }
}

crate::native::inputs::required! {
    Attach {
        result,
    }
    Msg {
        error,
        id,
    }
    PageTarget {
        target_id ["targetId"],
    }
    Response {
        error,
    }
    ResultObj {
        value,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Msg {
        error ["error"],
        id ["id"],
    }
    ResultObj {
        value ["value"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ResultObj {
        description_or_unserializablevalue ["description", "unserializableValue"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Probed {
        result => {},
    }
    ResultObj {
        description,
        type_field ["type"] => "undefined",
        unserializable_value ["unserializableValue"],
    }
}

crate::native::inputs::assign! {
    Out {
        set_recent_dialogs ["recent_dialogs"],
    }
}
