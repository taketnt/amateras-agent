//! Board presentation and manual transition rules. Kernel gates apply separately.
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub const ARCHIVED: &str = "archived";
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Column {
    pub key: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
    pub drag_target: bool,
}
impl Column {
    pub const fn new(key: &'static str, label: &'static str) -> Self {
        Self {
            key,
            label,
            icon: "?",
            drag_target: true,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct Workflow {
    pub columns: &'static [Column],
    pub manual: &'static [(&'static str, &'static [&'static str])],
}
impl IntoIterator for &Workflow {
    type Item = &'static Column;
    type IntoIter = std::slice::Iter<'static, Column>;
    fn into_iter(self) -> Self::IntoIter {
        self.columns.iter()
    }
}
impl Workflow {
    pub fn keys(&self) -> Vec<&'static str> {
        self.columns.iter().map(|c| c.key).collect()
    }
    pub fn column(&self, key: &str) -> Option<&'static Column> {
        self.columns.iter().find(|c| c.key == key)
    }
    fn require(&self, key: &str) -> Result<(), String> {
        self.column(key)
            .map(|_| ())
            .ok_or_else(|| format!("unknown kanban workflow column {key:?}"))
    }
    pub fn can_move(&self, src: &str, dst: &str) -> Result<bool, String> {
        if src != ARCHIVED {
            self.require(src)?;
        }
        if src == dst {
            return Ok(false);
        }
        if dst == ARCHIVED {
            return Ok(true);
        }
        self.require(dst)?;
        Ok(self
            .manual
            .iter()
            .any(|(s, d)| *s == src && d.contains(&dst)))
    }
    pub fn validate(&self) -> Result<(), String> {
        let keys: BTreeSet<_> = self.keys().into_iter().collect();
        if keys.len() != self.columns.len() {
            return Err("duplicate column keys".into());
        }
        if keys.contains(ARCHIVED) {
            return Err("archived is reserved".into());
        }
        let mut used = BTreeSet::new();
        for &(src, dsts) in self.manual {
            if !used.insert(src)
                || src != ARCHIVED && !keys.contains(src)
                || dsts.iter().any(|&d| !keys.contains(d))
            {
                return Err(format!("invalid manual moves from {src:?}"));
            }
        }
        Ok(())
    }
    pub fn to_dict(&self) -> Value {
        let columns: Vec<_> = self
            .columns
            .iter()
            .map(|c| json!({"key":c.key,"label":c.label,"icon":c.icon,"drag_target":c.drag_target}))
            .collect();
        let manual: BTreeMap<_, _> = self
            .manual
            .iter()
            .map(|&(s, d)| (s, d.iter().copied().collect::<BTreeSet<_>>()))
            .collect();
        json!({"columns":columns,"manual":manual,"archived":ARCHIVED})
    }
}
pub const DEFAULT_WORKFLOW: Workflow = Workflow {
    columns: &[
        Column {
            key: "triage",
            label: "Triage",
            icon: "◇",
            drag_target: true,
        },
        Column {
            key: "todo",
            label: "Todo",
            icon: "◻",
            drag_target: true,
        },
        Column {
            key: "scheduled",
            label: "Scheduled",
            icon: "⏱",
            drag_target: false,
        },
        Column {
            key: "ready",
            label: "Ready",
            icon: "▶",
            drag_target: true,
        },
        Column {
            key: "running",
            label: "Running",
            icon: "●",
            drag_target: false,
        },
        Column {
            key: "blocked",
            label: "Blocked",
            icon: "⊘",
            drag_target: true,
        },
        Column {
            key: "review",
            label: "Review",
            icon: "◎",
            drag_target: false,
        },
        Column {
            key: "done",
            label: "Done",
            icon: "✓",
            drag_target: true,
        },
    ],
    manual: &[
        ("triage", &["todo", "ready"]),
        ("todo", &["triage", "scheduled", "ready"]),
        ("scheduled", &["triage", "todo", "ready"]),
        (
            "ready",
            &["triage", "todo", "scheduled", "blocked", "review", "done"],
        ),
        (
            "running",
            &[
                "triage",
                "todo",
                "scheduled",
                "ready",
                "blocked",
                "review",
                "done",
            ],
        ),
        ("blocked", &["triage", "todo", "scheduled", "ready", "done"]),
        ("review", &["triage", "todo", "ready", "done"]),
        ("done", &["triage", "todo", "ready"]),
        (ARCHIVED, &["triage", "todo", "ready"]),
    ],
};
pub const DEFAULT_STATUSES: &[&str] = &[
    DEFAULT_WORKFLOW.columns[0].key,
    DEFAULT_WORKFLOW.columns[1].key,
    DEFAULT_WORKFLOW.columns[2].key,
    DEFAULT_WORKFLOW.columns[3].key,
    DEFAULT_WORKFLOW.columns[4].key,
    DEFAULT_WORKFLOW.columns[5].key,
    DEFAULT_WORKFLOW.columns[6].key,
    DEFAULT_WORKFLOW.columns[7].key,
    ARCHIVED,
];
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matrix() {
        let w = DEFAULT_WORKFLOW;
        w.validate().unwrap();
        assert_eq!(w.keys().len() + 1, DEFAULT_STATUSES.len());
        assert_eq!(
            w.to_dict()["manual"]["review"],
            json!(["done", "ready", "todo", "triage"])
        );
        for &s in DEFAULT_STATUSES {
            assert!(!w.can_move(s, s).unwrap());
            assert_eq!(w.can_move(s, ARCHIVED), Ok(s != ARCHIVED));
            assert!(!w.can_move(s, "running").unwrap());
        }
        assert!(w.can_move("missing", "missing").is_err());
        assert!(w.can_move("ready", "missing").is_err());
    }
}
