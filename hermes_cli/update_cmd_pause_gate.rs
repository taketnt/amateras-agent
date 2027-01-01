//! Bind each working-tree move to a durable pause record before any file changes.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TreeState {
    pub pre_sha: String,
    pub dirty_at_pause: BTreeSet<String>,
    pub fingerprint: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Baseline {
    pub pause_id: String,
    pub before: TreeState,
    pub move_targets: BTreeSet<String>,
    pub move_paths: BTreeSet<String>,
    pub landed: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Token {
    pub pause_id: String,
    pub baselines: Vec<Baseline>,
}

#[derive(Default)]
pub struct Bounds {
    pub targets: BTreeSet<String>,
    pub paths: BTreeSet<String>,
    pub revert: bool,
}

pub trait PauseRecord {
    fn tree_state(&mut self) -> Option<TreeState>;
    fn write_resume_needed(&mut self, token: &Token) -> Result<(), String>;
    fn torn_by_move(&self, before: &TreeState, after: &TreeState) -> Option<Vec<String>>;
}

pub fn checkout_move<T>(
    token: &mut Token,
    mut bounds: Bounds,
    record: &mut impl PauseRecord,
    step: impl FnOnce(&mut bool) -> Result<T, String>,
) -> Result<T, String> {
    let mut whole = false;
    bounds.targets.retain(|target| !target.is_empty());
    if token.pause_id.is_empty()
        || (bounds.targets.is_empty() && bounds.paths.is_empty() && !bounds.revert)
    {
        return step(&mut whole);
    }
    let Some(before) = record.tree_state() else {
        return step(&mut whole);
    };
    if bounds.revert {
        bounds.paths.extend(before.dirty_at_pause.iter().cloned());
    }
    let id = format!("{}@{}", token.pause_id, before.pre_sha);
    let index = token.baselines.iter().position(|b| {
        b.before.pre_sha == before.pre_sha && (b.pause_id == id || b.pause_id == token.pause_id)
    });
    let i = match index {
        Some(index) => index,
        None => {
            token.baselines.push(Baseline {
                pause_id: id,
                before: before.clone(),
                move_targets: BTreeSet::new(),
                move_paths: BTreeSet::new(),
                landed: BTreeMap::new(),
            });
            token.baselines.len() - 1
        }
    };
    token.baselines[i].move_targets.extend(bounds.targets);
    token.baselines[i].move_paths.extend(bounds.paths);
    record.write_resume_needed(token)?;
    let result = step(&mut whole);
    if let Some(after) = record.tree_state() {
        if after.pre_sha != before.pre_sha {
            let torn = record.torn_by_move(&before, &after);
            whole = torn.as_ref().is_some_and(Vec::is_empty);
            if let Some(paths) = torn {
                token.baselines[i].landed.insert(after.pre_sha, paths);
            }
        } else {
            whole |= before == after;
        }
        if whole && token.baselines[i].pause_id != token.pause_id {
            token.baselines.remove(i);
        }
    }
    record.write_resume_needed(token)?;
    result
}

crate::native::inputs::fields! {
    @module result_inputs;
    Step {
        whole,
    }
}

crate::native::inputs::required! {
    Baseline {
        pause_id,
    }
    Found {
        dirty_at_pause,
        pre_sha,
    }
    Now {
        dirty_at_pause,
        pre_sha,
    }
}

crate::native::inputs::edits! {
    Baseline {
        setdefault_landed insert ["landed"] => {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Record {
        saves: Vec<Token>,
        reject: bool,
    }

    impl PauseRecord for Record {
        fn tree_state(&mut self) -> Option<TreeState> {
            Some(TreeState {
                pre_sha: format!("r{}", self.saves.len()),
                dirty_at_pause: BTreeSet::from(["x".into()]),
                fingerprint: "f".into(),
            })
        }

        fn write_resume_needed(&mut self, token: &Token) -> Result<(), String> {
            if self.reject {
                return Err("write failed".into());
            }
            self.saves.push(token.clone());
            Ok(())
        }

        fn torn_by_move(&self, _: &TreeState, _: &TreeState) -> Option<Vec<String>> {
            Some(vec!["x".into()])
        }
    }

    #[test]
    fn durable_record_precedes_mutation_and_retains_partial_moves() {
        let mut token = Token {
            pause_id: "pause".into(),
            ..Token::default()
        };
        let mut store = Record {
            saves: Vec::new(),
            reject: true,
        };
        let revert = || Bounds {
            revert: true,
            ..Bounds::default()
        };
        let failed: Result<(), _> = checkout_move(&mut token, revert(), &mut store, |_| panic!());
        assert!(failed.is_err());
        store.reject = false;
        let result = checkout_move(&mut token, revert(), &mut store, |_| {
            Err::<(), _>("partial".into())
        });
        assert_eq!(result.unwrap_err(), "partial");
        assert_eq!(store.saves.len(), 2);
        assert!(store.saves[0].baselines[0].move_paths.contains("x"));
        assert_eq!(store.saves[1].baselines[0].landed["r1"], ["x"]);
    }
}
