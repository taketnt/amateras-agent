//! A ledger belongs to one workspace. Operations on a ledger require exclusive access.
use std::collections::BTreeMap;
#[derive(Clone, Debug)]
pub struct View {
    pub version: String,
    pub complete: bool,
    pub blind_patch: bool,
    pub seq: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    SiblingWrote,
    Changed,
    BlindPatch,
    Partial,
    Unseen,
}
#[derive(Default)]
pub struct FileLedger {
    views: BTreeMap<String, BTreeMap<String, View>>,
    writers: BTreeMap<String, (String, u64)>,
    seq: u64,
}
impl FileLedger {
    pub fn sequence(&self) -> u64 {
        self.seq
    }
    pub fn view_of(&self, task: &str, path: &str) -> Option<&View> {
        self.views.get(task)?.get(path)
    }
    pub fn has_complete_view(&self, task: &str, path: &str) -> bool {
        self.view_of(task, path).is_some_and(|v| v.complete)
    }
    pub fn saw(&mut self, task: &str, path: &str, version: &str, complete: bool) {
        let complete = complete
            || self
                .view_of(task, path)
                .is_some_and(|v| v.complete && v.version == version);
        self.seq += 1;
        let data = self.views.entry(task.into()).or_default();
        data.insert(
            path.into(),
            View {
                version: version.into(),
                complete,
                blind_patch: false,
                seq: self.seq,
            },
        );
        if data.len() > 4096 {
            if let Some(k) = data.iter().min_by_key(|v| v.1.seq).map(|x| x.0.clone()) {
                data.remove(&k);
            }
        }
    }
    pub fn wrote(&mut self, task: &str, path: &str, version: &str, blind: bool) {
        self.saw(task, path, version, !blind);
        if blind {
            if let Some(v) = self.views.get_mut(task).and_then(|m| m.get_mut(path)) {
                v.blind_patch = true;
                v.complete = false;
            }
        }
        self.writers.insert(path.into(), (task.into(), self.seq));
        if self.writers.len() > 4096 {
            if let Some(k) = self
                .writers
                .iter()
                .min_by_key(|v| v.1 .1)
                .map(|x| x.0.clone())
            {
                self.writers.remove(&k);
            }
        }
    }
    pub fn decide(
        &self,
        task: &str,
        path: &str,
        current: Option<&str>,
        whole: bool,
    ) -> Result<(), Refusal> {
        let Some(version) = current else {
            return Ok(());
        };
        let view = self.view_of(task, path);
        if self
            .writers
            .get(path)
            .is_some_and(|(owner, seq)| owner != task && view.is_none_or(|v| *seq > v.seq))
        {
            return Err(Refusal::SiblingWrote);
        }
        match view {
            Some(v) if v.version != version => Err(Refusal::Changed),
            Some(v) if whole && v.blind_patch => Err(Refusal::BlindPatch),
            Some(v) if !v.complete && (whole || !v.blind_patch) => Err(Refusal::Partial),
            None if whole => Err(Refusal::Unseen),
            _ => Ok(()),
        }
    }
    pub fn known_reads(&self, task: &str) -> Vec<String> {
        self.views
            .get(task)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }
    pub fn writes_since(
        &self,
        task: &str,
        seq: u64,
        paths: &[String],
    ) -> BTreeMap<String, Vec<String>> {
        let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for p in paths {
            if let Some((owner, n)) = self.writers.get(p) {
                if owner != task && *n > seq {
                    out.entry(owner.clone()).or_default().push(p.clone());
                }
            }
        }
        out
    }
    pub fn invalidate(&mut self, path: &str) {
        for views in self.views.values_mut() {
            views.remove(path);
        }
        self.writers.remove(path);
    }
    pub fn forget_task(&mut self, task: &str) {
        self.views.remove(task);
    }
    pub fn clear(&mut self) {
        self.views.clear();
        self.writers.clear();
    }
}
pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[Input::new(
        "AMATERAS_DISABLE_FILE_STATE_GUARD",
        InputType::Text,
        None,
    )]
};

crate::native::records::labels! {
    Refusal {
        SiblingWrote => "sibling_wrote",
        Changed => "changed",
        Partial => "partial_view",
        Unseen => "never_read",
        BlindPatch => "blind_patch",
    }
}

pub const MAX_PATHS_PER_AGENT: usize = 4096;
pub const MAX_GLOBAL_WRITERS: usize = 4096;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sibling_and_stale() {
        let mut l = FileLedger::default();
        l.saw("a", "f", "1", true);
        l.wrote("b", "f", "2", false);
        assert_eq!(
            l.decide("a", "f", Some("2"), true),
            Err(Refusal::SiblingWrote)
        );
        l.saw("a", "f", "2", true);
        assert_eq!(l.decide("a", "f", Some("3"), false), Err(Refusal::Changed));
    }
}
