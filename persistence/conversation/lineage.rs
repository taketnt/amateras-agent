//! Conversation lineage contracts and local projections.
use super::super::core::identity::{JsonValue, MessageId, SessionId};
use super::{
    messages::{ConversationMessage, NewMessage, RowStamp},
    sessions::SessionRecord,
};
use std::collections::HashMap;
#[derive(Clone, Debug, PartialEq)]
pub struct CompressionChild {
    pub session_id: SessionId,
    pub source: String,
    pub model: Option<String>,
    pub model_config: Option<HashMap<String, JsonValue>>,
    pub system_prompt: Option<String>,
    pub cwd: Option<String>,
    pub profile_name: Option<String>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct LineageAdoption {
    pub ok: bool,
    pub adopted: bool,
    pub donor_retired: bool,
    pub imported: Vec<SessionId>,
    pub skipped: Vec<SessionId>,
    pub detached: i64,
    pub errors: Vec<String>,
    pub missing: Option<SessionId>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct PublishCompressionChildOptions {
    pub compression_lock_holder: Option<String>,
    pub require_compression_lease: bool,
    pub require_lease_refresh: bool,
    pub lease_ttl_seconds: f64,
    pub watermark: Option<MessageId>,
    pub watermark_ceiling: Option<MessageId>,
    pub excluded_tail_ids: Option<Vec<MessageId>>,
    pub excluded_tail_uids: Option<Vec<String>>,
}
impl Default for PublishCompressionChildOptions {
    fn default() -> Self {
        Self {
            compression_lock_holder: Default::default(),
            require_compression_lease: true,
            require_lease_refresh: false,
            lease_ttl_seconds: 300.0,
            watermark: Default::default(),
            watermark_ceiling: Default::default(),
            excluded_tail_ids: Default::default(),
            excluded_tail_uids: Default::default(),
        }
    }
}
pub trait LineageRepository {
    type Error;
    fn publish_compression_child(
        &self,
        parent_session_id: SessionId,
        child: CompressionChild,
        handoff: Vec<NewMessage>,
        options: PublishCompressionChildOptions,
    ) -> Result<Vec<RowStamp>, Self::Error>;
    fn reopen_orphaned_compression(&self, session_id: SessionId) -> Result<bool, Self::Error>;
    fn finalize_orphaned_compression_children(&self) -> Result<i64, Self::Error>;
    fn stamp_legacy_compression_chains(&self) -> Result<i64, Self::Error>;
    fn set_compression_fallback_streak(
        &self,
        session_id: SessionId,
        value: i64,
    ) -> Result<(), Self::Error>;
    fn set_compression_ineffective_count(
        &self,
        session_id: SessionId,
        value: i64,
    ) -> Result<(), Self::Error>;
    fn set_compression_overload_streak(
        &self,
        session_id: SessionId,
        value: i64,
    ) -> Result<(), Self::Error>;
    fn increment_compression_overload_streak(
        &self,
        session_id: SessionId,
    ) -> Result<Option<i64>, Self::Error>;
    fn set_compression_recovery_deadline(
        &self,
        session_id: SessionId,
        deadline: Option<f64>,
    ) -> Result<(), Self::Error>;
    fn tip(&self, session_id: SessionId) -> Result<SessionId, Self::Error>;
    fn lineage(&self, session_id: SessionId) -> Result<Vec<SessionId>, Self::Error>;
    fn chain(&self, session_id: SessionId) -> Result<Vec<SessionId>, Self::Error>;
    fn conversation_root(&self, session_id: SessionId) -> Result<SessionId, Self::Error>;
    fn tool_rotation_root(&self, session_id: SessionId) -> Result<SessionId, Self::Error>;
    fn rotation_lineage(&self, session_id: SessionId) -> Result<Vec<SessionId>, Self::Error>;
    fn is_fork_child(&self, session_id: SessionId) -> Result<bool, Self::Error>;
    fn is_compression_child(&self, child: SessionRecord) -> Result<bool, Self::Error>;
    fn resolve_resume_target(&self, session_id: SessionId) -> Result<SessionId, Self::Error>;
    fn resume_lineage_ids(&self, session_id: SessionId) -> Result<Vec<SessionId>, Self::Error>;
    fn delegated_child_lineage_ids(
        &self,
        session_id: SessionId,
    ) -> Result<Vec<SessionId>, Self::Error>;
    fn delegate_descendant_ids(&self, session_id: SessionId)
        -> Result<Vec<SessionId>, Self::Error>;
    fn current_segments(
        &self,
        session_ids: Vec<SessionId>,
    ) -> Result<HashMap<SessionId, SessionId>, Self::Error>;
    fn ancestor_display_prefix(
        &self,
        session_id: SessionId,
    ) -> Result<Vec<ConversationMessage>, Self::Error>;
    fn compression_fallback_streak(&self, session_id: SessionId) -> Result<i64, Self::Error>;
    fn compression_ineffective_count(&self, session_id: SessionId) -> Result<i64, Self::Error>;
    fn compression_overload_streak(&self, session_id: SessionId) -> Result<i64, Self::Error>;
    fn compression_recovery_deadline(&self, session_id: SessionId) -> Result<f64, Self::Error>;
}
impl CompressionChild {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.session_id.0.is_empty() {
            return Err("CompressionChild.session_id must be non-empty");
        }
        if self.source.is_empty() {
            return Err("CompressionChild.source must be non-empty");
        }
        Ok(())
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    LineageAdoption {
        ok,
        adopted,
        donor_retired,
        imported [many SessionId] => [],
        skipped [many SessionId] => [],
        detached => 0,
        errors => [],
        missing [optional SessionId] => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sqlite_chain_excludes_forks_and_delegates() -> rusqlite::Result<()> {
        use crate::persistence::sqlite::conversation::lineage::SQLiteLineageRepository;
        let db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch(r#"CREATE TABLE sessions(id PRIMARY KEY,parent_session_id,source,created_source,model_config,end_reason,started_at,ended_at,last_activity_at,last_active,updated_at);
CREATE TABLE messages(session_id,body);
INSERT INTO sessions(id,parent_session_id,source,created_source,model_config,end_reason,started_at) VALUES
('root',NULL,'cli',NULL,NULL,'compression',1),
('child','root','cli',NULL,NULL,NULL,2),
('fork','root','cli',NULL,'{"_forked_from":"root"}',NULL,3),
('delegate','root','cli','subagent',NULL,NULL,4);"#)?;
        let repo = SQLiteLineageRepository::new(&db);
        assert_eq!(
            repo.chain("root".into())?,
            vec![SessionId("root".into()), SessionId("child".into())]
        );
        assert_eq!(repo.tip("root".into())?, SessionId("child".into()));
        Ok(())
    }
    #[test]
    fn compression_requires_identity_and_lease() {
        let mut child = CompressionChild {
            session_id: "".into(),
            source: "cli".into(),
            model: None,
            model_config: None,
            system_prompt: None,
            cwd: None,
            profile_name: None,
        };
        assert!(child.validate().is_err());
        child.session_id = "child".into();
        assert_eq!(child.validate(), Ok(()));
        let options = PublishCompressionChildOptions::default();
        assert!(options.require_compression_lease);
        assert_eq!(options.lease_ttl_seconds, 300.0);
    }
}
