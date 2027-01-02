use crate::persistence::{
    core::errors::{PersistenceError, StaleFenceKind},
    gateway::hosted_rooms::*,
};
use rusqlite::{Connection, OptionalExtension, Params};
use std::collections::BTreeSet;

pub fn sql(e: rusqlite::Error) -> HostedRoomError {
    PersistenceError::PermanentStoreError(e.to_string()).into()
}
pub fn error(kind: RoomErrorKind, msg: &str) -> HostedRoomError {
    HostedRoomError::Room {
        kind,
        message: msg.into(),
    }
}
pub fn invalid(msg: impl ToString) -> HostedRoomError {
    error(RoomErrorKind::HostedRoomError, &msg.to_string())
}
pub fn fenced_update(
    c: &Connection,
    query: &str,
    args: impl Params,
    failure: HostedRoomError,
) -> RoomResult<()> {
    if c.execute(query, args).map_err(sql)? != 1 {
        return Err(failure);
    }
    Ok(())
}
pub fn table_exists(c: &Connection, table: &str) -> RoomResult<bool> {
    c.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name=?)",
        [table],
        |r| r.get(0),
    )
    .map_err(sql)
}
pub fn table_columns(c: &Connection, table: &str) -> RoomResult<BTreeSet<String>> {
    let mut s = c
        .prepare("SELECT name FROM pragma_table_info(?)")
        .map_err(sql)?;
    let rows = s.query_map([table], |r| r.get(0)).map_err(sql)?;
    rows.collect::<rusqlite::Result<_>>().map_err(sql)
}
pub fn epoch(c: &Connection, expected: i64) -> RoomResult<()> {
    let current: Option<i64> = c
        .query_row(
            "SELECT epoch FROM runtime_epoch WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(sql)?;
    if current != Some(expected) {
        return Err(PersistenceError::FenceStale {
            kind: StaleFenceKind::StaleEpoch,
            entity: "runtime_epoch".into(),
            entity_id: "singleton".into(),
        }
        .into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fences_tables_and_epoch() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE runtime_epoch(singleton INTEGER, epoch INTEGER); INSERT INTO runtime_epoch VALUES(1, 7); CREATE TABLE t(a, b);").unwrap();
        assert!(table_exists(&c, "t").unwrap() && !table_exists(&c, "missing").unwrap());
        assert_eq!(
            table_columns(&c, "t")
                .unwrap()
                .into_iter()
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        assert!(table_columns(&c, "missing").unwrap().is_empty());
        assert!(epoch(&c, 7).is_ok());
        assert!(epoch(&c, 8).is_err());
        assert!(fenced_update(&c, "UPDATE t SET a=1", [], invalid("lost")).is_err());
        c.execute("INSERT INTO t VALUES(0, 0)", []).unwrap();
        assert!(fenced_update(&c, "UPDATE t SET a=1", [], invalid("lost")).is_ok());
    }
}
