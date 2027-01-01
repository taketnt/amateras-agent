//! Memory providers are owned by a single manager. No process-global fallback
//! is permitted when several profiles share a host.
use super::memory_provider::MemoryMessage;
use crate::persistence::{
    conversation::messages::{MessageRepository, TranscriptRead},
    core::identity::SessionId,
};
use std::path::{Path, PathBuf};
pub const CALLER_PROFILE_REFUSAL: &str = "memory_caller_profile_unresolved";
pub const SHARED_INSTANCE_REFUSAL: &str = "memory_provider_instance_shared";
pub fn refused_tool_message(name: &str) -> String {
    format!("Memory tool '{name}' refused. Check Amateras error logs.")
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemoryScope {
    home: PathBuf,
    agent: Option<String>,
}
pub fn bound_scope(home: &Path, agent: Option<&str>) -> Result<MemoryScope, String> {
    if !home.is_absolute()
        || !home.is_dir()
        || agent.is_some_and(|s| s.trim().is_empty() || s.chars().any(char::is_control))
    {
        return Err(CALLER_PROFILE_REFUSAL.into());
    }
    Ok(MemoryScope {
        home: home.canonicalize().map_err(|_| CALLER_PROFILE_REFUSAL)?,
        agent: agent.map(str::to_owned),
    })
}
impl MemoryScope {
    pub fn home(&self) -> &Path {
        &self.home
    }
    pub fn agent_identity(&self) -> Option<&str> {
        self.agent.as_deref()
    }
    pub fn verify(&self, caller: &MemoryScope) -> Result<(), String> {
        if caller != self || !self.home.canonicalize().is_ok_and(|p| p == self.home) {
            return Err(CALLER_PROFILE_REFUSAL.into());
        }
        Ok(())
    }
}
pub fn caller_scope(
    bound: &MemoryScope,
    explicit: Option<&Path>,
    agent: Option<&str>,
    multiplexed: bool,
    process_home: &Path,
) -> Result<MemoryScope, String> {
    if multiplexed && explicit.is_none() {
        return Err(CALLER_PROFILE_REFUSAL.into());
    }
    let caller = bound_scope(explicit.unwrap_or(process_home), agent)?;
    bound.verify(&caller)?;
    Ok(caller)
}
pub struct SessionHistory {
    owner: MemoryScope,
    session_id: SessionId,
}
impl SessionHistory {
    pub fn new(owner: MemoryScope, session_id: SessionId) -> Self {
        Self { owner, session_id }
    }
    pub fn read<R: MessageRepository>(
        &self,
        caller: &MemoryScope,
        limit: usize,
        open: impl FnOnce(&Path) -> Result<R, String>,
        mut scrub: impl FnMut(&str) -> String,
    ) -> Result<Vec<MemoryMessage>, String> {
        self.owner.verify(caller)?;
        if !(1..=100).contains(&limit) {
            return Err("Memory history limit must be between 1 and 100".into());
        }
        if self.session_id.0.trim().is_empty() {
            return Ok(vec![]);
        }
        let reader = open(self.owner.home())?;
        let rows = reader
            .read_transcript(
                self.session_id.clone(),
                TranscriptRead {
                    limit: Some(limit as i64),
                    latest: true,
                    ..Default::default()
                },
            )
            .map_err(|_| "Memory transcript unavailable")?;
        let skip = rows.len().saturating_sub(limit);
        Ok(rows
            .into_iter()
            .skip(skip)
            .filter_map(|row| {
                if row.session_id != self.session_id
                    || !matches!(row.role.as_str(), "user" | "assistant")
                    || row.display_kind.is_some_and(|s| !s.is_empty())
                    || row.content_truncated
                {
                    return None;
                }
                Some(MemoryMessage {
                    role: row.role,
                    text: scrub(row.content.as_str()?),
                })
            })
            .collect())
    }
}

crate::native::inputs::required! {
    Bound {
        agent_identity,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Bound {
        agent_identity,
        home_key,
    }
}

crate::native::inputs::assign! {
    Scope {
        set_agent_identity ["agent_identity"],
    }
}

crate::native::inputs::checks! {
    Bound {
        has_agent_identity ["agent_identity"] truthy,
    }
}
