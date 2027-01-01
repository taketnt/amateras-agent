use sha2::{Digest, Sha256};
use std::collections::VecDeque;
struct Seen {
    task: String,
    name: String,
    path: String,
    id: String,
    digest: [u8; 32],
}
#[derive(Default)]
pub struct Views(VecDeque<Seen>);
impl Views {
    /// Only remember results that were actually delivered. Explicitly release any
    /// view later replaced by a budget placeholder.
    pub fn remember(&mut self, task: &str, name: &str, path: &str, id: &str, text: &str) -> bool {
        if task.is_empty() || id.is_empty() {
            return false;
        }
        let digest = Sha256::digest(text).into();
        let same = |v: &Seen| v.task == task && v.name == name && v.path == path;
        if self.0.iter().any(|v| same(v) && v.digest == digest) {
            return true;
        }
        self.0.retain(|v| !same(v));
        if self.0.len() == 200 {
            self.0.pop_front();
        }
        self.0.push_back(Seen {
            task: task.into(),
            name: name.into(),
            path: path.into(),
            id: id.into(),
            digest,
        });
        false
    }
    pub fn release(&mut self, task: &str, id: &str) {
        self.0.retain(|v| v.task != task || v.id != id)
    }
    pub fn reset(&mut self, task: &str) {
        self.0.retain(|v| v.task != task)
    }
}

crate::native::records::snapshot! {
    pub struct View {
        comparison: String,
        call_id: String,
        length: i64,
        delivered: String,
        requested: (String, String),
        link: Option<std::path::PathBuf>,
    }
}

crate::native::inputs::fields! {
    Message {
        content,
        tool_call_id,
    }
    Payload {
        name,
        readiness_status,
        setup_needed,
    }
}

pub const SKILL_VIEW_DEDUP_CAP: usize = 200;

crate::native::inputs::checks! {
    Payload {
        readiness_status_is_setup_needed ["readiness_status"] eq => "setup_needed",
    }
}
