//! Read-only worker receipt streams.
use super::executions::WorkerExecutionId;
use crate::persistence::authority::admissions::Object;
use crate::persistence::core::errors::PersistenceError;
use crate::persistence::core::fences::ExecutionGeneration;
use crate::persistence::core::identity::SessionId;

#[derive(Clone, PartialEq, Debug)]
pub struct WorkerToolDispatch {
    pub execution_id: WorkerExecutionId,
    pub session_id: SessionId,
    pub generation: ExecutionGeneration,
    pub sequence: i64,
    pub tool_call_id: String,
    pub tool_name: String,
    pub dispatched_at: f64,
}

pub trait WorkerReceiptReads {
    fn claim_origin(
        &self,
        execution_id: WorkerExecutionId,
        session_id: SessionId,
    ) -> Result<SessionId, PersistenceError>;
    fn publication_target(
        &self,
        execution_id: WorkerExecutionId,
        session_id: SessionId,
        generation: ExecutionGeneration,
        sequence: i64,
        operation: String,
        payload: Object,
    ) -> Result<SessionId, PersistenceError>;
    fn tool_dispatches(
        &self,
        session_id: SessionId,
    ) -> Result<Vec<WorkerToolDispatch>, PersistenceError>;
}

#[cfg(test)]
mod sqlite_tests {
    use super::*;
    use crate::persistence::{
        authority::vocabulary::admission_fingerprint,
        sqlite::workers::executions::SQLiteWorkerExecutionRepository,
    };
    use serde_json::json;
    #[test]
    fn replay_requires_exact_publication_and_current_generation() {
        let mut db = rusqlite::Connection::open_in_memory().unwrap();
        let id = || WorkerExecutionId("run".into());
        let target = |repo: &dyn WorkerReceiptReads, op: &str, g, seq| {
            repo.publication_target(
                id(),
                "parent".into(),
                ExecutionGeneration::new(g),
                seq,
                op.into(),
                Object::new(),
            )
        };
        assert_eq!(
            target(
                &SQLiteWorkerExecutionRepository::new(&mut db),
                "other",
                1,
                1
            )
            .unwrap()
            .0,
            "parent"
        );
        db.execute_batch(r#"CREATE TABLE sessions(id,runtime_generation);
CREATE TABLE worker_executions(execution_id,session_id,owner_epoch,generation,status,last_sequence);
CREATE TABLE worker_receipts(execution_id,sequence,result_json,payload_digest);
INSERT INTO sessions VALUES('child',2);
INSERT INTO worker_executions VALUES('run','child',1,2,'terminal',3);
INSERT INTO worker_receipts VALUES('run',3,'{"worker_assignment":{"parent":"middle"}}','other'),
('run',1,'{"tool_dispatch":{"session_id":"parent","tool_call_id":"a","tool_name":"read","dispatched_at":1}}','other');"#).unwrap();
        let publish = "compression.publish";
        let digest = admission_fingerprint("parent", &json!({"operation":publish,"payload":{}}));
        db.execute(r#"INSERT INTO worker_receipts VALUES('run',2,'{"worker_assignment":{"parent":"parent"}}',?)"#,[digest]).unwrap();
        let repo = &SQLiteWorkerExecutionRepository::new(&mut db) as &dyn WorkerReceiptReads;
        assert_eq!(repo.claim_origin(id(), "child".into()).unwrap().0, "parent");
        assert_eq!(target(repo, publish, 2, 2).unwrap().0, "child");
        assert_eq!(
            target(repo, publish, 2, 3).unwrap_err().refusal_reason(),
            Some("permission_denied")
        );
        assert_eq!(
            target(repo, publish, 1, 2).unwrap_err().refusal_reason(),
            Some("stale_generation")
        );
        let rows = repo.tool_dispatches("child".into()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].session_id.0, "parent");
        assert_eq!(rows[0].sequence, 1);
        assert!(repo.tool_dispatches("parent".into()).unwrap().is_empty());
    }
}
