#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    #[default]
    Active,
    Stale,
    Archived,
}
#[derive(Default, Clone, Debug)]
pub struct Usage {
    pub state: State,
    pub locked: bool,
    pub pinned: bool,
    pub loaded: u64,
    pub last_used: Option<u64>,
}
impl Usage {
    pub fn record_load(&mut self, now: u64) {
        self.loaded = self.loaded.saturating_add(1);
        self.last_used = Some(now.max(self.last_used.unwrap_or(0)));
        if self.state == State::Stale {
            self.state = State::Active
        }
    }
    pub fn mark_stale(&mut self, cutoff: u64) -> bool {
        if self.locked
            || self.pinned
            || self.state != State::Active
            || self.last_used.is_none_or(|n| n >= cutoff)
        {
            return false;
        }
        self.state = State::Stale;
        true
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        installed || {},
    }
    Record {
        agent_created,
        created_by,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Rec {
        created_by,
        last_reused_patch_generation,
        locked,
        patch_generation,
        pinned,
        state,
        use_count,
    }
}

crate::native::inputs::required! {
    Facts {
        changed,
        previous_state,
    }
    Meta {
        name,
    }
    Rec {
        created_by,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Cur {
        prune_builtins => false,
    }
    Facts {
        reuse_after_patch,
        reused,
        use_count,
    }
}

crate::native::inputs::assign! {
    Rec {
        set_archived_at ["archived_at"],
        set_created_at ["created_at"],
        set_patch_generation ["patch_generation"],
        set_state ["state"],
    }
}

crate::native::inputs::checks! {
    Rec {
        has_pinned ["pinned"] truthy,
    }
    Record {
        agent_created_is_true ["agent_created"] eq => true,
        created_by_is_agent ["created_by"] eq => "agent",
    }
}

use crate::{
    agent::prompt_builder::read_regular_text,
    utils::files::{atomic_json_write_with, WriteOptions},
};
use serde_json::{json, Value};
use std::{fs, io, path::Path, sync::Mutex};

pub fn activity_count(record: &Value) -> i64 {
    ["use_count", "view_count", "patch_count"]
        .into_iter()
        .map(|key| match &record[key] {
            Value::Bool(v) => i64::from(*v),
            Value::String(v) => v.trim().parse().unwrap_or_default(),
            Value::Number(n) => n
                .as_i64()
                .unwrap_or_else(|| n.as_f64().unwrap_or_default() as i64),
            _ => 0,
        })
        .fold(0, i64::saturating_add)
}

fn raw(root: &Path) -> io::Result<Option<String>> {
    let path = root.join(".usage.json");
    match fs::symlink_metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
        Ok(_) => read_regular_text(&path, &mut (2 * 1024 * 1024u64))
            .map(Some)
            .map_err(|_| io::ErrorKind::InvalidData.into()),
    }
}
fn decode(data: Option<&str>) -> io::Result<Value> {
    let mut rows: Value =
        serde_json::from_str(data.unwrap_or("{}").trim_start_matches('\u{feff}'))?;
    rows.as_object_mut()
        .ok_or(io::ErrorKind::InvalidData)?
        .retain(|_, v| v.is_object());
    Ok(rows)
}
/// For edits, propagate damaged metadata rather than treating it as unlocked.
pub fn load_usage_strict(root: &Path) -> io::Result<Value> {
    decode(raw(root)?.as_deref())
}
pub fn load_usage(root: &Path) -> Value {
    load_usage_strict(root).unwrap_or_else(|_| json!({}))
}

pub fn set_locked(root: &Path, name: &str, locked: bool) -> io::Result<()> {
    static WRITER: Mutex<()> = Mutex::new(());
    let _guard = WRITER
        .lock()
        .map_err(|_| io::Error::other("usage lock unavailable"))?;
    if !crate::agent::skill_utils::valid_identifier(name)
        || name.contains('/')
        || root.canonicalize()? != root
        || !root.is_dir()
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let original = raw(root)?;
    let mut rows = decode(original.as_deref())?;
    rows[name]["locked"] = locked.into();
    if serde_json::to_vec_pretty(&rows)?.len() > 2 * 1024 * 1024 - 1 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let check = || {
        if raw(root)? != original {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        Ok(())
    };
    atomic_json_write_with(
        &root.join(".usage.json"),
        &rows,
        &WriteOptions {
            mode: Some(0o600),
            before_replace: Some(&check),
            ..Default::default()
        },
        false,
        true,
    )
}
