//! Explicit local import. Never merge rooms, transfer credentials or resume another host's leases.
use super::_hosted_rooms_common::*;
use crate::persistence::gateway::hosted_rooms::RoomResult;
use rusqlite::{params_from_iter, types::Value, Connection, OpenFlags};
use std::{collections::BTreeSet, path::Path};

pub fn copy_rows(
    dst: &Connection,
    source: &Path,
    only: Option<&BTreeSet<String>>,
) -> RoomResult<Vec<String>> {
    if dst.is_autocommit() {
        return Err(invalid("import requires a write transaction"));
    }
    let mut src = Connection::open_with_flags(
        source,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW,
    )
    .map_err(sql)?;
    src.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")
        .map_err(sql)?;
    let src = src.transaction().map_err(sql)?;
    if !table_exists(&src, "hosted_rooms")? {
        return Ok(vec![]);
    }
    let mut rooms = src
        .prepare("SELECT room_id FROM hosted_rooms ORDER BY room_id")
        .map_err(sql)?;
    let mut copied = vec![];
    for row in rooms
        .query_map([], |r| r.get::<_, String>(0))
        .map_err(sql)?
    {
        let id = row.map_err(sql)?;
        if only.is_some_and(|ids|!ids.contains(&id)) || dst.query_row("SELECT EXISTS(SELECT 1 FROM hosted_rooms WHERE room_id=?1 UNION ALL SELECT 1 FROM hosted_room_retired_ids WHERE room_id=?1)",[&id],|r|r.get::<_,bool>(0)).map_err(sql)? {continue}
        for t in [
            "hosted_room_links",
            "hosted_room_driver_tasks",
            "hosted_room_attachments",
            "hosted_room_owed_revokes",
            "hosted_room_remote_runs",
        ] {
            if table_exists(&src, t)?
                && src
                    .query_row(
                        &format!("SELECT EXISTS(SELECT 1 FROM {t} WHERE room_id=?)"),
                        [&id],
                        |r| r.get::<_, bool>(0),
                    )
                    .map_err(sql)?
            {
                return Err(invalid("room requires a specialized migration"));
            }
        }
        for t in [
            "hosted_rooms",
            "hosted_room_events",
            "hosted_room_retired_ids",
        ] {
            if !table_exists(&src, t)? {
                continue;
            }
            let fields: Vec<_> = table_columns(&src, t)?
                .intersection(&table_columns(dst, t)?)
                .filter(|x| x.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
                .cloned()
                .collect();
            let cols = fields.join(",");
            let marks = vec!["?"; fields.len()].join(",");
            let mut read = src
                .prepare(&format!("SELECT {cols} FROM {t} WHERE room_id=?"))
                .map_err(sql)?;
            let mut write = dst
                .prepare(&format!("INSERT INTO {t}({cols}) VALUES({marks})"))
                .map_err(sql)?;
            let mut rows = read.query([&id]).map_err(sql)?;
            while let Some(row) = rows.next().map_err(sql)? {
                let data = (0..fields.len())
                    .map(|i| row.get::<_, Value>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .map_err(sql)?;
                write.execute(params_from_iter(data)).map_err(sql)?;
            }
        }
        fenced_update(dst,"UPDATE hosted_rooms SET event_bytes=(SELECT COALESCE(sum(length(CAST(event_id||kind||actor_json||payload_json AS BLOB))),0) FROM hosted_room_events WHERE room_id=?1) WHERE room_id=?1 AND next_seq=(SELECT count(*)+1 FROM hosted_room_events WHERE room_id=?1) AND next_seq=(SELECT COALESCE(max(seq),0)+1 FROM hosted_room_events WHERE room_id=?1)",[&id],invalid("incomplete room log"))?;
        dst.execute("INSERT OR IGNORE INTO hosted_room_retired_ids SELECT room_id,disbanded_at FROM hosted_rooms WHERE room_id=? AND disbanded_at IS NOT NULL",[&id]).map_err(sql)?;
        copied.push(id)
    }
    Ok(copied)
}

pub fn matches_skip_tables(value: &str) -> bool {
    matches!(
        value,
        "hosted_room_driver_leases" | "hosted_room_router_claims"
    )
}
