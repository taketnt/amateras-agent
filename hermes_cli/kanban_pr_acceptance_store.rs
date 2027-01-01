//! Network reads happen outside SQLite transactions. The terminal writer
//! owns the final transaction and must commit a negative receipt too.
use super::kanban_pr_acceptance::{collect_acceptance, parse_pr, GitHub};
use rusqlite::{params, Connection, OptionalExtension, Result, Transaction, TransactionBehavior};
use serde_json::Value;

#[derive(Debug, PartialEq)]
struct Snapshot {
    run: Option<i64>,
    status: String,
    contract: Option<String>,
    assignee: Option<String>,
}
fn snapshot(db: &Connection, id: &str) -> Result<Option<Snapshot>> {
    db.query_row(
        "SELECT current_run_id,status,completion_contract,assignee FROM tasks WHERE id=?1",
        [id],
        |r| {
            Ok(Snapshot {
                run: r.get(0)?,
                status: r.get(1)?,
                contract: r.get(2)?,
                assignee: r.get(3)?,
            })
        },
    )
    .optional()
}
pub struct Prepared {
    task_id: String,
    owner: Snapshot,
    receipt: Value,
}
impl Prepared {
    pub fn receipt(&self) -> &Value {
        &self.receipt
    }
}
pub enum Acceptance {
    Refused,
    LocalOnly,
    Prepared(Prepared),
}
pub fn prepare_acceptance(
    db: &mut Connection,
    id: &str,
    expected_run_id: Option<i64>,
    metadata: &Value,
    host: &mut dyn GitHub,
) -> Result<Acceptance> {
    super::kanban_db_connect::check_write(db)?;
    if !db.is_autocommit() {
        return Ok(Acceptance::Refused);
    }
    let Some(mut owner) = snapshot(db, id)? else {
        return Ok(Acceptance::Refused);
    };
    let contract = owner.contract.as_deref().unwrap_or_default();
    if matches!(contract, "" | "local-only") {
        return Ok(Acceptance::LocalOnly);
    }
    if !matches!(
        owner.status.as_str(),
        "running" | "ready" | "blocked" | "review"
    ) || (expected_run_id.is_some() && owner.run != expected_run_id)
    {
        return Ok(Acceptance::Refused);
    }
    let published = metadata["published_pr"].as_str();
    if let Some(url) =
        published.filter(|url| parse_pr(url).is_some_and(|(repo, _)| repo == contract))
    {
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if snapshot(&tx, id)?.as_ref() != Some(&owner) {
            return Ok(Acceptance::Refused);
        }
        if tx.execute(
            "UPDATE tasks SET completion_contract=?1 WHERE id=?2",
            params![url, id],
        )? != 1
        {
            return Ok(Acceptance::Refused);
        }
        tx.commit()?;
        owner.contract = Some(url.into());
    }
    let receipt = collect_acceptance(
        host,
        owner.contract.as_deref().unwrap_or_default(),
        published,
        owner.assignee.as_deref(),
    );
    Ok(Acceptance::Prepared(Prepared {
        task_id: id.into(),
        owner,
        receipt,
    }))
}
pub fn record_acceptance(tx: &Transaction<'_>, id: &str, prepared: Prepared) -> Result<bool> {
    super::kanban_db_connect::check_write(tx)?;
    if prepared.task_id != id || snapshot(tx, id)?.as_ref() != Some(&prepared.owner) {
        return Ok(false);
    }
    let r = prepared.receipt;
    tx.execute("INSERT INTO task_events(task_id,run_id,kind,payload,created_at) VALUES(?1,?2,'pr_acceptance',?3,unixepoch())",
        params![id,prepared.owner.run,r.to_string()])?;
    if r["ok"] != true {
        let detail = format!(
            "PR acceptance {}: {} {}",
            r["classification"].as_str().unwrap_or("infra"),
            r["detail"].as_str().unwrap_or(""),
            r["recovery"].as_str().unwrap_or("")
        );
        tx.execute(
            "UPDATE tasks SET last_failure_error=?1 WHERE id=?2",
            params![detail, id],
        )?;
        return Ok(false);
    }
    Ok(true)
}
crate::native::inputs::fields! {
    Metadata {
        published_pr,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Receipt {
        detail => "",
    }
}

crate::native::inputs::required! {
    Receipt {
        classification,
        ok,
        recovery,
    }
}

#[cfg(test)]
mod tests {
    use super::super::kanban_pr_acceptance::Failure;
    use super::*;
    struct Unavailable;
    impl GitHub for Unavailable {
        fn api(
            &mut self,
            _: Option<&str>,
            _: &str,
            _: Option<&str>,
            _: bool,
            _: u32,
        ) -> std::result::Result<Value, Failure> {
            Err(Failure::Auth)
        }
    }
    #[test]
    fn binding_is_sticky() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute_batch("CREATE TABLE tasks(id TEXT,current_run_id INTEGER,status TEXT,completion_contract TEXT,assignee TEXT);
            INSERT INTO tasks VALUES('a',1,'running','o/r','owner');")?;
        for n in [1, 2] {
            let metadata =
                serde_json::json!({"published_pr":format!("https://github.com/o/r/pull/{n}")});
            let Acceptance::Prepared(p) =
                prepare_acceptance(&mut db, "a", Some(1), &metadata, &mut Unavailable)?
            else {
                panic!()
            };
            assert_eq!(
                p.owner.contract.as_deref(),
                Some("https://github.com/o/r/pull/1")
            );
            assert_eq!(
                p.receipt()["classification"],
                if n == 1 { "auth" } else { "missing" }
            );
        }
        Ok(())
    }
}
