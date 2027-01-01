//! Conversation search contracts and local projections.
use super::super::core::identity::{MessageId, SessionId};
pub const MAX_SEARCH_QUERY_CHARS: i64 = 2048;
pub const FTS_TOOL_CONTENT_PREFIX_CHARS: i64 = 8192;
pub const SEARCH_RESULT_FIELDS: &[&str] = &[
    "id",
    "session_id",
    "role",
    "snippet",
    "timestamp",
    "tool_name",
    "source",
    "model",
    "session_started",
    "context",
];
#[derive(Clone, Debug, PartialEq)]
pub struct SenderScope {
    pub source: String,
    pub user_id: String,
    pub chat_id: String,
    pub include_dms: bool,
}
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum SearchSort {
    Relevance,
    Newest,
    Oldest,
}
impl SearchSort {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Relevance => "relevance",
            Self::Newest => "newest",
            Self::Oldest => "oldest",
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub struct SearchContext {
    pub role: String,
    pub content: String,
}
#[derive(Clone, Debug, PartialEq, Default)]
pub struct SearchHit {
    pub message_id: Option<MessageId>,
    pub session_id: Option<SessionId>,
    pub role: Option<String>,
    pub snippet: Option<String>,
    pub timestamp: Option<f64>,
    pub tool_name: Option<String>,
    pub source: Option<String>,
    pub model: Option<String>,
    pub session_started: Option<f64>,
    pub context: Vec<SearchContext>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SearchIndexRebuildStatus {
    total: i64,
    indexed: i64,
}
#[derive(Clone, Debug, PartialEq)]
pub struct SearchMessagesOptions {
    pub source_filter: Option<Vec<String>>,
    pub exclude_sources: Option<Vec<String>>,
    pub role_filter: Option<Vec<String>>,
    pub limit: i64,
    pub offset: i64,
    pub sort: SearchSort,
    pub include_inactive: bool,
    pub fields: Option<Vec<String>>,
    pub after_ts: Option<i64>,
    pub before_ts: Option<i64>,
    pub session_ids: Option<Vec<String>>,
    pub compacted_in_session: Option<Vec<String>>,
    pub sender_scope: Option<SenderScope>,
}
impl Default for SearchMessagesOptions {
    fn default() -> Self {
        Self {
            source_filter: Default::default(),
            exclude_sources: Default::default(),
            role_filter: Default::default(),
            limit: 20,
            offset: 0,
            sort: SearchSort::Relevance,
            include_inactive: false,
            fields: Default::default(),
            after_ts: Default::default(),
            before_ts: Default::default(),
            session_ids: Default::default(),
            compacted_in_session: Default::default(),
            sender_scope: Default::default(),
        }
    }
}
pub trait SessionSearch {
    type Error;
    fn rebuild_search_index(&self) -> Result<i64, Self::Error>;
    fn retry_deferred_search_recovery(&self) -> Result<bool, Self::Error>;
    fn search_messages(
        &self,
        query: String,
        options: SearchMessagesOptions,
    ) -> Result<Vec<SearchHit>, Self::Error>;
    fn any_term_query(&self, query: String) -> Result<Option<String>, Self::Error>;
    fn search_index_rebuild_status(&self) -> Result<Option<SearchIndexRebuildStatus>, Self::Error>;
}
impl SenderScope {
    pub fn admits(
        &self,
        source: Option<&str>,
        user_id: Option<&str>,
        chat_id: Option<&str>,
        chat_type: Option<&str>,
    ) -> bool {
        !self.user_id.is_empty()
            && source == Some(&self.source)
            && user_id == Some(&self.user_id)
            && (chat_id == Some(&self.chat_id) || self.include_dms && chat_type == Some("dm"))
    }
}
impl SearchIndexRebuildStatus {
    pub fn new(total: i64, indexed: i64) -> Result<Self, &'static str> {
        if total <= 0 {
            return Err("SearchIndexRebuildStatus.total must be positive");
        }
        Ok(Self { total, indexed })
    }
    pub fn total(&self) -> i64 {
        self.total
    }
    pub fn indexed(&self) -> i64 {
        self.indexed
    }
    pub fn percent(&self) -> i128 {
        (100 * i128::from(self.indexed) / i128::from(self.total)).min(100)
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SenderScope {
        source,
        user_id,
        chat_id,
        include_dms => false,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    SearchContext {
        role,
        content,
    }
}

crate::native::records::labels! {
    SearchSort {
        Relevance => "relevance",
        Newest => "newest",
        Oldest => "oldest",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sqlite_paging_respects_negative_bounds_and_tool_order() -> rusqlite::Result<()> {
        use crate::persistence::sqlite::conversation::search::SQLiteSessionSearch;
        let db = rusqlite::Connection::open_in_memory()?;
        db.execute_batch(
            "CREATE TABLE sessions(id,source,model,started_at,user_id,chat_id,chat_type);
INSERT INTO sessions VALUES('s','cli',NULL,1,NULL,NULL,NULL);
CREATE TABLE messages(session_id,body);",
        )?;
        for ts in [2, 1, 2] {
            let body = serde_json::json!({"role":"tool","content":"sample","timestamp":ts});
            db.execute("INSERT INTO messages VALUES('s',?)", [body.to_string()])?;
        }
        let repo = SQLiteSessionSearch::new(&db);
        let ids = |limit, offset, sort| -> rusqlite::Result<Vec<i64>> {
            let options = SearchMessagesOptions {
                limit,
                offset,
                sort,
                role_filter: Some(vec!["tool".into()]),
                ..Default::default()
            };
            Ok(repo
                .search_messages("sample".into(), options)?
                .into_iter()
                .map(|hit| hit.message_id.unwrap().0)
                .collect())
        };
        assert_eq!(ids(-1, -2, SearchSort::Relevance)?, [3, 1, 2]);
        assert_eq!(ids(1, 1, SearchSort::Newest)?, [1]);
        assert_eq!(ids(-1, 0, SearchSort::Oldest)?, [2, 1, 3]);
        assert!(ids(0, 0, SearchSort::Newest)?.is_empty());
        Ok(())
    }

    #[test]
    fn sender_is_scoped_even_in_dms() {
        let mut s = SenderScope {
            source: "slack".into(),
            user_id: "u".into(),
            chat_id: "room".into(),
            include_dms: false,
        };
        assert!(s.admits(Some("slack"), Some("u"), Some("room"), None));
        assert!(!s.admits(Some("slack"), Some("u"), None, Some("dm")));
        s.include_dms = true;
        assert!(s.admits(Some("slack"), Some("u"), None, Some("dm")));
        assert!(!s.admits(Some("other"), Some("u"), None, Some("dm")));
        assert!(!s.admits(Some("slack"), None, None, Some("dm")));
    }
    #[test]
    fn rebuild_progress() {
        assert!(SearchIndexRebuildStatus::new(0, 0).is_err());
        assert_eq!(SearchIndexRebuildStatus::new(3, 2).unwrap().percent(), 66);
        assert_eq!(
            SearchIndexRebuildStatus::new(3, i64::MAX)
                .unwrap()
                .percent(),
            100
        );
        assert_eq!(SearchMessagesOptions::default().limit, 20);
    }
}
