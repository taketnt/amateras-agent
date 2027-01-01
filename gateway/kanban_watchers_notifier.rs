//! Claim a range under the SQLite writer lock, release it before any host interaction.
use super::kanban_watchers_common::Board;
use super::stream_consumer_redact::redact_to_fixpoint;
use rusqlite::{params, Connection, TransactionBehavior};
use serde_json::{json, Value};
use std::{collections::HashMap, path::PathBuf};

pub const MAX_SEND_FAILURES: u8 = 12;
pub const WAKE_KINDS: [&str; 8] = [
    "completed",
    "gave_up",
    "crashed",
    "timed_out",
    "blocked",
    "review_requested",
    "changes_requested",
    "block_loop_detected",
];

#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct Key {
    pub task: String,
    pub platform: String,
    pub chat: String,
    pub thread: String,
    pub owner: String,
    pub created: i64,
}
pub struct Subscription {
    pub key: Key,
    pub user: Option<String>,
    pub user_alt: Option<String>,
    pub chat_type: Option<String>,
    pub metadata: Value,
    pub mode: String,
    pub last_ping: i64,
}
impl Subscription {
    pub fn scope(&self) -> Option<&str> {
        ["scope_id", "guild_id", "slack_team_id", "team_id"]
            .iter()
            .find_map(|k| self.metadata[*k].as_str().filter(|s| !s.is_empty()))
    }
    pub fn thread_like(&self) -> bool {
        let kind = self
            .chat_type
            .as_deref()
            .filter(|s| !s.is_empty())
            .or_else(|| self.metadata["chat_type"].as_str())
            .unwrap_or("");
        !self.key.thread.is_empty()
            || matches!(
                kind.trim().to_ascii_lowercase().as_str(),
                "thread" | "forum" | "forum_post" | "forum-post" | "topic"
            )
    }
}
#[derive(Clone, Copy)]
pub struct Route {
    pub push: bool,
    pub warnings: bool,
}
pub struct Event {
    pub id: i64,
    pub kind: String,
    pub payload: Value,
}
pub fn diagnostic_event(e: &Event) -> bool {
    match e.kind.as_str() {
        "crashed" | "timed_out" | "gave_up" => true,
        "blocked" | "block_loop_detected" => e.payload["kind"] != "needs_input",
        "status" => matches!(e.payload["status"].as_str(), Some("blocked" | "triage")),
        _ => false,
    }
}
pub struct Delivery {
    pub sub: Subscription,
    pub board: String,
    pub events: Vec<Event>,
    pub route: Route,
    pub title: String,
    pub assignee: String,
    pub session: String,
    pub archived: bool,
    path: PathBuf,
    old: i64,
    cursor: i64,
    result: String,
}

fn object(s: Option<String>) -> Value {
    s.and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}
pub fn collect(
    board: &Board,
    allow_unowned: bool,
    gc_cutoff: Option<i64>,
    authorize: &dyn Fn(&Subscription) -> Option<Route>,
) -> rusqlite::Result<Vec<Delivery>> {
    let check = board.open(false)?;
    if !check.query_row("SELECT EXISTS(SELECT 1 FROM kanban_notify_subs)", [], |r| {
        r.get::<_, bool>(0)
    })? {
        return Ok(vec![]);
    }
    drop(check);
    let mut db = board.open(true)?;
    let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut deliveries = Vec::new();
    let mut expired = Vec::new();
    {
        let mut stmt=tx.prepare("SELECT s.task_id,s.platform,s.chat_id,s.thread_id,coalesce(s.notifier_profile,''),s.created_at,
            s.user_id,s.user_id_alt,s.chat_type,s.delivery_metadata,s.delivery_mode,s.last_ping_event_id,s.last_event_id,
            coalesce(t.title,s.task_id),coalesce(t.assignee,''),coalesce(t.session_id,''),coalesce(t.result,''),coalesce(t.status,''),
            coalesce((SELECT max(created_at) FROM task_events WHERE task_id=s.task_id),t.completed_at,t.created_at,0)
            FROM kanban_notify_subs s LEFT JOIN tasks t ON t.id=s.task_id")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let key = Key {
                task: row.get(0)?,
                platform: row.get(1)?,
                chat: row.get(2)?,
                thread: row.get(3)?,
                owner: row.get(4)?,
                created: row.get(5)?,
            };
            if key.owner.is_empty() && !allow_unowned {
                continue;
            }
            let sub = Subscription {
                key,
                user: row.get(6)?,
                user_alt: row.get(7)?,
                chat_type: row.get(8)?,
                metadata: object(row.get(9)?),
                mode: row.get(10)?,
                last_ping: row.get(11)?,
            };
            // Pure route lookup against a host-provided snapshot, including profile ownership.
            let Some(route) = authorize(&sub) else {
                continue;
            };
            let status: String = row.get(17)?;
            let activity: i64 = row.get(18)?;
            if matches!(status.as_str(), "done" | "blocked")
                && gc_cutoff.is_some_and(|t| activity < t)
            {
                expired.push(sub.key);
                continue;
            }
            let old: i64 = row.get(12)?;
            let mut events_stmt=tx.prepare_cached("SELECT id,kind,payload FROM task_events WHERE task_id=?1 AND id>?2
                AND kind IN ('completed','blocked','gave_up','crashed','timed_out','status','archived','unblocked','block_loop_detected','review_requested','changes_requested') ORDER BY id")?;
            let events = events_stmt
                .query_map(params![sub.key.task, old], |r| {
                    Ok(Event {
                        id: r.get(0)?,
                        kind: r.get(1)?,
                        payload: object(r.get(2)?),
                    })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let Some(cursor) = events.last().map(|e| e.id) else {
                continue;
            };
            deliveries.push(Delivery {
                sub,
                board: board.slug.clone(),
                events,
                route,
                title: row.get(13)?,
                assignee: row.get(14)?,
                session: row.get(15)?,
                archived: status == "archived",
                path: board.path.clone(),
                old,
                cursor,
                result: row.get(16)?,
            });
        }
    }
    for k in expired {
        tx.execute("DELETE FROM kanban_notify_subs WHERE task_id=? AND platform=? AND chat_id=? AND thread_id=? AND created_at=? AND coalesce(notifier_profile,'')=?",
            params![k.task,k.platform,k.chat,k.thread,k.created,k.owner])?;
    }
    for d in &deliveries {
        if !d.update(&tx, Action::Claim)? {
            return Err(rusqlite::Error::QueryReturnedNoRows);
        }
    }
    tx.commit()?;
    Ok(deliveries)
}

enum Action {
    Claim,
    Rewind,
    Ping(i64),
    Remove,
}
impl Delivery {
    fn update(&self, db: &Connection, action: Action) -> rusqlite::Result<bool> {
        let k = &self.sub.key;
        let (sql, expected, next) = match action {
            Action::Claim => (
                "UPDATE kanban_notify_subs SET last_event_id=?8",
                self.old,
                self.cursor,
            ),
            Action::Rewind => (
                "UPDATE kanban_notify_subs SET last_event_id=?8",
                self.cursor,
                self.old,
            ),
            Action::Ping(id) => (
                "UPDATE kanban_notify_subs SET last_ping_event_id=max(last_ping_event_id,?8)",
                self.cursor,
                id,
            ),
            Action::Remove => ("DELETE FROM kanban_notify_subs", self.cursor, self.cursor),
        };
        let sql=format!("{sql} WHERE task_id=?1 AND platform=?2 AND chat_id=?3 AND thread_id=?4 AND created_at=?5 AND coalesce(notifier_profile,'')=?6 AND last_event_id=?7 AND ?8 IS NOT NULL");
        Ok(db.execute(
            &sql,
            params![k.task, k.platform, k.chat, k.thread, k.created, k.owner, expected, next],
        )? == 1)
    }
    fn open(&self) -> rusqlite::Result<Connection> {
        Board {
            slug: self.board.clone(),
            path: self.path.clone(),
            archived: false,
        }
        .open(true)
    }
    pub fn record_ping(&mut self, id: i64) -> rusqlite::Result<bool> {
        if !self.events.iter().any(|e| e.id == id) || id <= self.sub.last_ping {
            return Ok(false);
        }
        let ok = self.update(&self.open()?, Action::Ping(id))?;
        if ok {
            self.sub.last_ping = id;
        }
        Ok(ok)
    }
    pub fn pings(&self) -> Vec<&Event> {
        if self.sub.mode == "wake" || (!self.route.push && self.sub.mode == "notify+wake") {
            return vec![];
        }
        self.events
            .iter()
            .filter(|e| {
                e.id > self.sub.last_ping
                    && !matches!(e.kind.as_str(), "archived" | "unblocked")
                    && (self.route.warnings || !diagnostic_event(e))
            })
            .collect()
    }
    /// Returned groups describe possible wakes. Execution requires separate host authorization.
    pub fn wake_groups(&self) -> Vec<Vec<&Event>> {
        if !matches!(self.sub.mode.as_str(), "wake" | "notify+wake") {
            return vec![];
        }
        let events: Vec<_> = self
            .events
            .iter()
            .filter(|e| WAKE_KINDS.contains(&e.kind.as_str()))
            .collect();
        if events.is_empty() {
            return vec![];
        }
        if self.route.warnings {
            return vec![events];
        }
        let (diag, normal): (Vec<_>, Vec<_>) =
            events.into_iter().partition(|e| diagnostic_event(e));
        [diag, normal]
            .into_iter()
            .filter(|v| !v.is_empty())
            .collect()
    }
    pub fn session_key(&self) -> &str {
        if self.route.push || self.sub.key.chat.is_empty() {
            &self.session
        } else {
            &self.sub.key.chat
        }
    }
    pub fn format_event(&self, e: &Event, redact: &dyn Fn(&str) -> String) -> Value {
        let safe = |s: &str, n: usize| safe_review_reason(s, n, redact);
        let field = |name: &str| e.payload[name].as_str().unwrap_or("");
        let summary = if e.kind == "completed" && field("summary").is_empty() {
            self.result.as_str()
        } else {
            field("summary")
        };
        let mut v = json!({"key":format!("gateway.kanban.ping.{}",e.kind),"task_id":self.sub.key.task,"board":self.board,
            "assignee":safe(&self.assignee,80),"title":safe(&self.title,120),"diagnostic":diagnostic_event(e)});
        match e.kind.as_str() {
            "completed" | "review_requested" => {
                v["handoff"] = json!(safe(summary.lines().next().unwrap_or(""), 200))
            }
            "changes_requested" => {
                for key in ["reason", "reviewer", "implementer"] {
                    v[key] = json!(safe(field(key), if key == "reason" { 160 } else { 48 }));
                }
            }
            "blocked" | "block_loop_detected" => {
                v["reason"] = json!(safe(field("reason"), 160));
                v["decision"] = json!(field("kind") == "needs_input");
                v["recurrences"] = json!(e.payload["recurrences"].as_u64());
            }
            "gave_up" => {
                v["failures"] = json!(e.payload["failures"].as_u64());
                v["error"] = json!(safe(field("error"), 160));
            }
            "status" => v["status"] = json!(safe(field("status"), 64)),
            "timed_out" => {
                v["minutes"] = json!(e.payload["limit_seconds"]
                    .as_f64()
                    .filter(|n| *n > 0.)
                    .map(|n| (n / 60.).round_ties_even().max(1.)))
            }
            _ => {}
        }
        v
    }
}
pub fn safe_review_reason(s: &str, limit: usize, redact: &dyn Fn(&str) -> String) -> String {
    let text = redact_to_fixpoint(s, redact)
        .split_whitespace()
        .map(|word| {
            if [
                "/Users/",
                "/home/",
                "/private/",
                "/tmp/",
                "/var/",
                "/etc/",
                "/workspace/",
                ":\\",
            ]
            .iter()
            .any(|p| word.contains(*p))
            {
                "[local path]"
            } else {
                word
            }
        })
        .collect::<Vec<_>>()
        .join(" ");
    if text.chars().count() <= limit {
        return text;
    }
    if limit == 0 {
        return String::new();
    }
    let mut clipped: String = text.chars().take(limit - 1).collect();
    clipped.push('…');
    clipped
}

pub enum Outcome {
    Delivered,
    Disconnected,
    WakeNotAccepted,
    Failed,
}
#[derive(Default)]
pub struct Failures(HashMap<(PathBuf, Key), u8>);
impl Failures {
    pub fn settle(&mut self, d: &Delivery, outcome: Outcome) -> rusqlite::Result<bool> {
        let key = (d.path.clone(), d.sub.key.clone());
        let db = d.open()?;
        let action = match outcome {
            Outcome::Disconnected | Outcome::WakeNotAccepted => Action::Rewind,
            Outcome::Delivered => {
                self.0.remove(&key);
                if d.archived {
                    Action::Remove
                } else {
                    return Ok(true);
                }
            }
            Outcome::Failed => {
                let count = self.0.entry(key.clone()).or_default();
                *count = count.saturating_add(1);
                if *count >= MAX_SEND_FAILURES {
                    Action::Remove
                } else {
                    Action::Rewind
                }
            }
        };
        let remove = matches!(action, Action::Remove);
        let changed = d.update(&db, action)?;
        if remove && changed {
            self.0.remove(&key);
        }
        Ok(changed)
    }
}

crate::native::inputs::fields! {
    Metadata {
        chat_type || "",
        guild_id,
        parent_chat_id,
        scope_id,
        thread_id,
    }
    Payload {
        implementer,
        reason,
        reviewer,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    BoardMeta {
        db_path,
        slug,
    }
    DeliveryMeta {
        chat_type || "",
        parent_chat_id,
    }
}

crate::native::inputs::required! {
    Sub {
        chat_id,
        platform,
        task_id,
        thread_id,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Metadata {
        scope_id_or_guild_id ["scope_id", "guild_id"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Sub {
        chat_type,
        delivery_metadata || {},
        delivery_mode || "notify",
        last_ping_event_id => 0,
        platform || "",
        task_id,
        user_id_alt,
    }
}

crate::native::inputs::assign! {
    Metadata {
        set_thread_id ["thread_id"],
    }
}

crate::native::inputs::checks! {
    Metadata {
        has_thread_id ["thread_id"] truthy,
    }
    Sub {
        has_thread_id ["thread_id"] truthy,
    }
}

crate::native::inputs::normalized! {
    Sub {
        platform_lower ["platform"] lower false true => "",
    }
}
