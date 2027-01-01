//! Recover an interrupted ZIP swap under one host-owned exclusive installation lock.
pub use super::_early_recovery::ZIP_SWAP_JOURNAL;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

const STAGE: &str = ".amateras-update-staging";
const OLD: &str = ".amateras-update-old";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Phase {
    Staging,
    Swapping,
    Committed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub name: String,
    pub existed: bool,
    pub staged: String,
    pub live: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Journal {
    pub phase: Phase,
    pub generation: String,
    pub entries: Vec<Entry>,
    pub temps: BTreeMap<String, String>,
}

fn names(base: &str, generation: &str) -> [String; 4] {
    [
        base.into(),
        format!("{base}{STAGE}"),
        format!("{base}{OLD}"),
        format!("{base}{OLD}.{generation}.tmp"),
    ]
}

pub fn parse_zip_swap_journal(raw: &str) -> Option<Journal> {
    if raw.len() > 4 * 1024 * 1024 {
        return None;
    }
    let data: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok()?;
    let phase = match data["phase"].as_str()? {
        "staging" => Phase::Staging,
        "swapping" => Phase::Swapping,
        "committed" => Phase::Committed,
        _ => return None,
    };
    let generation = data["gen"].as_str()?;
    if generation.len() != 12
        || !generation
            .bytes()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    {
        return None;
    }
    let mut reserved = BTreeSet::from([
        ZIP_SWAP_JOURNAL.to_owned(),
        format!("{ZIP_SWAP_JOURNAL}.lock"),
        ".git".into(),
        ".amateras".into(),
    ]);
    let mut permitted_temps = BTreeSet::new();
    let mut entries = Vec::new();
    for row in data["entries"].as_array()? {
        let [name, present, staged, live] = row.as_array()?.as_slice() else {
            return None;
        };
        let name = name.as_str()?;
        if name.is_empty()
            || name.ends_with(['.', ' '])
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
        {
            return None;
        }
        let paths = names(name, generation);
        for path in &paths {
            if !reserved.insert(path.to_lowercase()) {
                return None;
            }
        }
        permitted_temps.insert(paths[3].clone());
        entries.push(Entry {
            name: name.into(),
            existed: present.as_bool()?,
            staged: staged.as_str()?.into(),
            live: live.as_str()?.into(),
        });
    }
    let mut temps = BTreeMap::new();
    if let Some(raw_temps) = data.get("temps") {
        for (name, value) in raw_temps.as_object()? {
            if !permitted_temps.contains(name) {
                return None;
            }
            temps.insert(name.clone(), value.as_str()?.into());
        }
    }
    Some(Journal {
        phase,
        generation: generation.into(),
        entries,
        temps,
    })
}

impl Journal {
    pub fn encode(&self, pid: u32) -> Option<String> {
        let phase = match self.phase {
            Phase::Staging => "staging",
            Phase::Swapping => "swapping",
            Phase::Committed => "committed",
        };
        let entries: Vec<_> = self
            .entries
            .iter()
            .map(|e| json!([e.name, e.existed, e.staged, e.live]))
            .collect();
        let raw = json!({"phase":phase,"pid":pid,"gen":self.generation,"entries":entries,"temps":self.temps}).to_string();
        (pid > 0 && parse_zip_swap_journal(&raw).as_ref() == Some(self)).then_some(raw)
    }
}

pub fn zip_entry_identity(
    dev: u64,
    inode: u64,
    mode: u32,
    size: u64,
    mtime_ns: i128,
    filling: bool,
) -> String {
    if inode == 0 {
        return String::new();
    }
    let kind = mode & 0o170000;
    let base = format!("{dev}:{inode}:{kind:o}");
    if filling || kind == 0o040000 {
        base
    } else {
        format!("{base}:{size}:{mtime_ns}")
    }
}

#[derive(Clone, Debug)]
pub struct FileInfo {
    pub id: String,
    pub filling_id: String,
    pub regular: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    KeepAside,
    RemoveOwned,
    RestoreBackup,
    ReplaceStaged,
    ClearJournal,
}

/// A host holds the lock through the entire call. Recheck identities and never follow symlinks.
/// RestoreBackup refuses occupied destinations. ClearJournal compares the original journal bytes.
pub trait SwapHost {
    fn exclusive(&self) -> bool;
    fn journal(&self) -> Result<String, String>;
    fn inspect(&self, name: &str) -> Result<Option<FileInfo>, String>;
    fn is_prefix(&self, temp: &str, destination: &str) -> bool;
    fn approve(&self, action: Action, source: &str, destination: Option<&str>) -> bool;
    fn apply_verified(
        &mut self,
        action: Action,
        source: &str,
        expected: &str,
        destination: Option<(&str, &str)>,
    ) -> Result<(), String>;
}

fn apply(
    host: &mut impl SwapHost,
    op: Action,
    source: &str,
    expected: &str,
    target: Option<(&str, &str)>,
) -> Result<(), String> {
    if !host.exclusive() || !host.approve(op, source, target.map(|t| t.0)) {
        return Err("swap recovery denied".into());
    }
    host.apply_verified(op, source, expected, target)
}

fn discard(
    host: &mut impl SwapHost,
    path: &str,
    expected: &str,
    kept: &mut Vec<String>,
) -> Result<(), String> {
    let Some(info) = host.inspect(path)? else {
        return Ok(());
    };
    if !expected.is_empty() && expected == info.id {
        apply(host, Action::RemoveOwned, path, &info.id, None)
    } else {
        apply(host, Action::KeepAside, path, &info.id, None)?;
        kept.push(path.into());
        Ok(())
    }
}

#[derive(Default, Debug)]
pub struct Recovery {
    pub changed: bool,
    pub kept: Vec<String>,
    pub unsettled: Vec<String>,
}

fn settle(
    host: &mut impl SwapHost,
    journal: &Journal,
    entry: &Entry,
    result: &mut Recovery,
) -> Result<(), String> {
    let [dst, stage, old, tmp] = names(&entry.name, &journal.generation);
    let live = host.inspect(&dst)?;
    let backup = host.inspect(&old)?;
    let original = live
        .as_ref()
        .is_some_and(|f| !entry.live.is_empty() && f.id == entry.live);
    if let Some(prior) = backup {
        if (journal.phase == Phase::Swapping && !original) || (entry.existed && live.is_none()) {
            if !entry.live.is_empty() && prior.id != entry.live {
                return Err("changed backup".into());
            }
            if let Some(current) = live.as_ref().filter(|f| {
                prior.regular && f.regular && !entry.staged.is_empty() && f.id == entry.staged
            }) {
                apply(
                    host,
                    Action::ReplaceStaged,
                    &old,
                    &prior.id,
                    Some((&dst, &current.id)),
                )?;
            } else {
                discard(host, &dst, &entry.staged, &mut result.kept)?;
                apply(
                    host,
                    Action::RestoreBackup,
                    &old,
                    &prior.id,
                    Some((&dst, "")),
                )?;
            }
            result.changed = true;
        }
    } else if journal.phase == Phase::Swapping
        && !entry.existed
        && live.is_some()
        && host.inspect(&stage)?.is_none()
    {
        discard(host, &dst, &entry.staged, &mut result.kept)?;
        result.changed = true;
    } else if entry.existed && live.is_none() {
        return Err("missing live entry and backup".into());
    }
    discard(host, &stage, &entry.staged, &mut result.kept)?;
    discard(host, &old, &entry.live, &mut result.kept)?;
    if let Some(info) = host.inspect(&tmp)? {
        if info.regular
            && !info.filling_id.is_empty()
            && journal.temps.get(&tmp) == Some(&info.filling_id)
            && host.inspect(&dst)?.is_some_and(|f| f.regular)
            && host.is_prefix(&tmp, &dst)
        {
            apply(host, Action::RemoveOwned, &tmp, &info.id, None)?;
        } else {
            discard(host, &tmp, "", &mut result.kept)?;
        }
    }
    Ok(())
}

pub fn restore_interrupted_zip_swap(host: &mut impl SwapHost) -> Result<Recovery, String> {
    if !host.exclusive() {
        return Err("busy".into());
    }
    let raw = host.journal()?;
    let journal = parse_zip_swap_journal(&raw).ok_or("unrecognized journal")?;
    let mut result = Recovery::default();
    for entry in journal.entries.iter().rev() {
        if settle(host, &journal, entry, &mut result).is_err()
            || names(&entry.name, &journal.generation)[1..]
                .iter()
                .any(|p| !matches!(host.inspect(p), Ok(None)))
        {
            result.unsettled.push(entry.name.clone());
        }
    }
    if result.unsettled.is_empty() {
        apply(host, Action::ClearJournal, ZIP_SWAP_JOURNAL, &raw, None)?;
    }
    Ok(result)
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        entries,
        gen_field ["gen"],
        phase,
        temps => {},
    }
}

crate::native::inputs::required! {
    Data {
        phase,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_disjoint_top_level_paths_are_allowed() {
        let mut data =
            json!({"phase":"swapping","gen":"123456abcdef","entries":[["src",true,"a","b"]]});
        let journal = parse_zip_swap_journal(&data.to_string()).unwrap();
        assert!(journal.encode(7).is_some());
        data["entries"][0][0] = json!("../src");
        assert!(parse_zip_swap_journal(&data.to_string()).is_none());
        data["entries"] = json!([
            ["a", true, "", ""],
            ["a.amateras-update-old", false, "", ""]
        ]);
        assert!(parse_zip_swap_journal(&data.to_string()).is_none());
    }

    #[test]
    fn filling_identity_excludes_transient_size() {
        assert_eq!(
            zip_entry_identity(1, 2, 0o100644, 12, 44, true),
            "1:2:100000"
        );
        assert_eq!(
            zip_entry_identity(1, 2, 0o100644, 12, 44, false),
            "1:2:100000:12:44"
        );
    }
}
