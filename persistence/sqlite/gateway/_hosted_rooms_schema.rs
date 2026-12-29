use super::_hosted_rooms_common::*;
use crate::persistence::gateway::hosted_rooms::RoomResult;
use rusqlite::Connection;

const SCHEMA: &str = r#"
CREATE TABLE IF NOT EXISTS hosted_rooms (
            room_id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            members_json TEXT NOT NULL,
            authority_gateway_id TEXT NOT NULL,
            authority_epoch INTEGER NOT NULL DEFAULT 1 CHECK (authority_epoch >= 1),
            next_seq INTEGER NOT NULL DEFAULT 1 CHECK (next_seq >= 1),
            event_bytes INTEGER NOT NULL DEFAULT 0 CHECK (event_bytes >= 0),
            revision INTEGER NOT NULL DEFAULT 1 CHECK (revision >= 1),
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL,
            disbanded_at REAL
        );
CREATE TABLE IF NOT EXISTS hosted_room_events (
            room_id TEXT NOT NULL,
            seq INTEGER NOT NULL CHECK (seq >= 1),
            event_id TEXT NOT NULL,
            kind TEXT NOT NULL,
            actor_json TEXT NOT NULL,
            authority_epoch INTEGER CHECK (authority_epoch IS NULL OR authority_epoch >= 1),
            payload_json TEXT NOT NULL,
            created_at REAL NOT NULL,
            PRIMARY KEY (room_id, seq),
            UNIQUE (room_id, event_id),
            FOREIGN KEY (room_id) REFERENCES hosted_rooms(room_id)
        );
CREATE TABLE IF NOT EXISTS hosted_room_retired_ids (
            room_id TEXT PRIMARY KEY,
            retired_at REAL NOT NULL
        );
CREATE TABLE IF NOT EXISTS hosted_room_links (
            room_id TEXT NOT NULL,
            member_id TEXT NOT NULL,
            target_url TEXT NOT NULL,
            target_profile TEXT NOT NULL,
            grant TEXT NOT NULL,
            catalog_json TEXT NOT NULL,
            cancellation_scope_id TEXT NOT NULL,
            trace_id TEXT NOT NULL,
            transport_security TEXT NOT NULL,
            status TEXT NOT NULL DEFAULT 'ready',
            updated_at REAL NOT NULL,
            connection_id TEXT NOT NULL DEFAULT '',
            PRIMARY KEY (room_id, member_id)
        );
CREATE TABLE IF NOT EXISTS hosted_room_remote_runs (
            room_id TEXT NOT NULL,
            home_install_id TEXT NOT NULL,
            authority_gateway_id TEXT NOT NULL,
            authority_epoch INTEGER NOT NULL CHECK (authority_epoch >= 1),
            member_id TEXT NOT NULL,
            task_id TEXT NOT NULL,
            execution_generation INTEGER NOT NULL CHECK (execution_generation >= 1),
            target_install_id TEXT NOT NULL,
            target_profile TEXT NOT NULL,
            run_id TEXT NOT NULL,
            session_id TEXT NOT NULL,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL,
            PRIMARY KEY (
                room_id, home_install_id, authority_gateway_id, authority_epoch,
                member_id, target_install_id, target_profile, task_id,
                execution_generation
            )
        );
CREATE TABLE IF NOT EXISTS hosted_room_revoked_grants (
            scope_key TEXT PRIMARY KEY,
            expires_at REAL NOT NULL,
            revoked_before REAL NOT NULL
        );
CREATE TABLE IF NOT EXISTS hosted_room_peer_reservations (
            room_id TEXT NOT NULL,
            member_id TEXT NOT NULL,
            target_profile TEXT NOT NULL,
            authority_gateway_id TEXT NOT NULL,
            authority_epoch INTEGER NOT NULL CHECK (authority_epoch >= 1),
            expires_at REAL NOT NULL,
            revoked_at REAL,
            created_at REAL NOT NULL,
            updated_at REAL NOT NULL,
            PRIMARY KEY (room_id, member_id, target_profile)
        );
CREATE TABLE IF NOT EXISTS hosted_room_owed_revokes (
            room_id TEXT NOT NULL,
            member_id TEXT NOT NULL,
            grant_digest TEXT NOT NULL,
            target_url TEXT NOT NULL,
            grant TEXT NOT NULL,
            expires_at REAL NOT NULL,
            attempts INTEGER NOT NULL DEFAULT 0,
            next_attempt_at REAL NOT NULL,
            created_at REAL NOT NULL,
            held INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (room_id, member_id, grant_digest)
        );
CREATE TABLE IF NOT EXISTS hosted_room_gateway_handoffs(room_id TEXT PRIMARY KEY,handed_at REAL NOT NULL);
CREATE TABLE IF NOT EXISTS hosted_room_router_claims(room_id TEXT NOT NULL,discussion_event_id TEXT NOT NULL,owner TEXT NOT NULL,expires_at REAL NOT NULL,PRIMARY KEY(room_id,discussion_event_id));
CREATE INDEX IF NOT EXISTS hosted_room_events_kind_seq ON hosted_room_events(room_id,kind,seq);
CREATE INDEX IF NOT EXISTS hosted_rooms_updated ON hosted_rooms(updated_at DESC,room_id);
"#;

/// Run inside the same write transaction that opens the room store.
pub fn initialize(c: &Connection) -> RoomResult<()> {
    c.execute_batch(SCHEMA).map_err(sql)?;
    for (table, col, decl) in [
        ("hosted_rooms", "revision", "INTEGER NOT NULL DEFAULT 1"),
        ("hosted_rooms", "disbanded_at", "REAL"),
        ("hosted_rooms", "event_bytes", "INTEGER NOT NULL DEFAULT 0"),
        (
            "hosted_room_links",
            "connection_id",
            "TEXT NOT NULL DEFAULT ''",
        ),
        (
            "hosted_room_owed_revokes",
            "held",
            "INTEGER NOT NULL DEFAULT 0",
        ),
        ("hosted_room_peer_reservations", "revoked_at", "REAL"),
    ] {
        if !table_columns(c, table)?.contains(col) {
            c.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {col} {decl}"))
                .map_err(sql)?;
            if col == "event_bytes" {
                c.execute_batch("UPDATE hosted_rooms SET event_bytes=(SELECT COALESCE(sum(length(CAST(event_id||kind||actor_json||payload_json AS BLOB))),0) FROM hosted_room_events e WHERE e.room_id=hosted_rooms.room_id)").map_err(sql)?;
            }
        }
    }
    c.execute_batch("INSERT OR IGNORE INTO hosted_room_retired_ids SELECT room_id,disbanded_at FROM hosted_rooms WHERE disbanded_at IS NOT NULL").map_err(sql)?;
    Ok(())
}
