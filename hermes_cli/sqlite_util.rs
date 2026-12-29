//! Owned transactions close the connection. Borrowed writes leave it reusable.
pub use crate::sqlite_support::{add_column_if_missing, open_db};
use rusqlite::{Connection, Result, TransactionBehavior};

fn run<T>(
    conn: &mut Connection,
    behavior: TransactionBehavior,
    operation: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    let txn = conn.transaction_with_behavior(behavior)?;
    let value = operation(&txn)?;
    txn.commit()?;
    Ok(value)
}

pub fn transaction<T>(
    mut conn: Connection,
    immediate: bool,
    operation: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    let behavior = if immediate {
        TransactionBehavior::Immediate
    } else {
        TransactionBehavior::Deferred
    };
    run(&mut conn, behavior, operation)
}

pub fn write_txn<T>(
    conn: &mut Connection,
    operation: impl FnOnce(&Connection) -> Result<T>,
) -> Result<T> {
    run(conn, TransactionBehavior::Immediate, operation)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_write_rolls_back_and_connection_can_be_reused() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        db.execute("CREATE TABLE items (id INTEGER PRIMARY KEY)", [])?;
        let failed = write_txn(&mut db, |conn| {
            conn.execute("INSERT INTO items VALUES (1)", [])?;
            conn.execute("INSERT INTO items VALUES (1)", [])
        });
        assert!(failed.is_err());
        assert!(db.is_autocommit());
        write_txn(&mut db, |conn| {
            conn.execute("INSERT INTO items VALUES (1)", [])
        })?;
        let count: i64 = transaction(db, false, |conn| {
            conn.query_row("SELECT count(*) FROM items", [], |r| r.get(0))
        })?;
        assert_eq!(count, 1);
        Ok(())
    }

    #[test]
    fn automatic_rollback_preserves_original_error() -> Result<()> {
        let mut db = Connection::open_in_memory()?;
        let result = write_txn(&mut db, |conn| {
            conn.execute_batch("ROLLBACK")?;
            Err::<(), _>(rusqlite::Error::InvalidQuery)
        });
        assert!(matches!(result, Err(rusqlite::Error::InvalidQuery)));
        assert!(db.is_autocommit());
        Ok(())
    }
}
