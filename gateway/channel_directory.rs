//! Local target directory built from trusted adapter snapshots and conversation records.
use super::platform_registry::SUPPORTED;
use crate::persistence::conversation::sessions::SessionRepository;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Write},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};
fn supported(p: &str) -> bool {
    p != "api_server" && SUPPORTED.contains(&p)
}
fn read(path: &Path) -> Value {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}))
}
fn field<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v[k].as_str().map(str::trim).filter(|s| !s.is_empty())
}
fn normalize(value: &str) -> String {
    value.trim_start_matches('#').trim().to_lowercase()
}
fn label(v: &Value) -> String {
    let name = field(v, "name").unwrap_or_default();
    field(v, "type").map_or_else(|| name.to_owned(), |kind| format!("{name} ({kind})"))
}
pub fn normalize_adapter_channels(input: &Value) -> Vec<Value> {
    let mut entries = vec![];
    let mut seen = HashSet::new();
    for row in input.as_array().into_iter().flatten() {
        let id = match &row["id"] {
            Value::String(s) => s.trim().to_owned(),
            Value::Number(n) => n.to_string(),
            _ => continue,
        };
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        let mut entry = json!({"id":id,"name":field(row,"name").unwrap_or(&id),"type":field(row,"type").unwrap_or("dm")});
        for k in ["thread_id", "guild"] {
            if let Some(v) = field(row, k) {
                entry[k] = json!(v)
            }
        }
        entries.push(entry)
    }
    entries
}
fn qualify_clashes(entries: &mut [Value], added: usize) {
    let mut labels = HashMap::<String, Vec<usize>>::new();
    for (i, v) in entries.iter().enumerate() {
        labels
            .entry(normalize(field(v, "name").unwrap_or_default()))
            .or_default()
            .push(i);
        labels.entry(normalize(&label(v))).or_default().push(i);
    }
    let mut clashes = HashSet::new();
    for group in labels.into_values() {
        if group.iter().any(|&i| i >= added) && group.iter().any(|&i| i != group[0]) {
            clashes.extend(group)
        }
    }
    for i in clashes {
        let v = &mut entries[i];
        v["name"] = json!(format!(
            "{} / {}",
            field(v, "id").unwrap_or_default(),
            field(v, "name").unwrap_or_default()
        ));
    }
}
pub fn apply_channel_aliases(platforms: &mut Value, aliases: &Value) {
    if !platforms.is_object() {
        return;
    }
    for (platform, map) in aliases.as_object().into_iter().flatten() {
        if !supported(platform) || !map.is_object() {
            continue;
        }
        let Some(channels) = platforms.as_object_mut().and_then(|m| {
            m.entry(platform.clone())
                .or_insert_with(|| json!([]))
                .as_array_mut()
        }) else {
            continue;
        };
        for (id, name) in map.as_object().into_iter().flatten() {
            let Some(name) = name.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
                continue;
            };
            if id.trim().is_empty() {
                continue;
            }
            if let Some(row) = channels.iter_mut().find(|v| v["id"] == id.as_str()) {
                row["name"] = json!(name)
            } else {
                channels.push(json!({"id":id,"name":name,"type":"dm","thread_id":null}))
            }
        }
    }
}
fn origin_entry(origin: &Value, kind: &str) -> Option<Value> {
    let chat = field(origin, "chat_id")?;
    let mut name = field(origin, "chat_name")
        .or_else(|| field(origin, "user_name"))
        .unwrap_or(chat)
        .to_owned();
    let mut id = chat.to_owned();
    if let Some(thread) = field(origin, "thread_id") {
        id = format!("{chat}:{thread}");
        let topic = field(origin, "chat_topic")
            .map(String::from)
            .unwrap_or_else(|| format!("topic {thread}"));
        name = format!("{name} / {topic}");
    }
    Some(json!({"id":id,"name":name,"type":kind,"thread_id":origin["thread_id"]}))
}
pub fn build_channel_directory(
    repo: &impl SessionRepository,
    home: &Path,
    adapters: &Value,
    configured: &Value,
) -> Value {
    let mut platforms = json!({});
    for (platform, snapshot) in adapters.as_object().into_iter().flatten() {
        if !supported(platform) {
            continue;
        }
        let mut entries = if snapshot.is_array() {
            normalize_adapter_channels(snapshot)
        } else {
            let mut rows = vec![];
            if let Ok(items) = repo.list_gateway_sessions(Some(platform.to_owned()), false) {
                for item in items {
                    let s = item.session;
                    let origin = if let Some(data) = s.origin {
                        json!(data)
                    } else {
                        json!({"chat_id":s.chat_id,"thread_id":s.thread_id,"chat_name":s.display_name})
                    };
                    if let Some(row) = origin_entry(&origin, s.chat_type.as_deref().unwrap_or("dm"))
                    {
                        rows.push(row)
                    }
                }
            }
            if rows.is_empty() {
                let old = read(&home.join("sessions/sessions.json"));
                for (key, item) in old.as_object().into_iter().flatten() {
                    if key.starts_with('_') || item["origin"]["platform"] != platform.as_str() {
                        continue;
                    }
                    if let Some(row) =
                        origin_entry(&item["origin"], field(item, "chat_type").unwrap_or("dm"))
                    {
                        rows.push(row)
                    }
                }
            }
            normalize_adapter_channels(&Value::Array(rows))
        };
        let start = entries.len();
        let mut ids: HashSet<String> = entries
            .iter()
            .filter_map(|v| field(v, "id").map(String::from))
            .collect();
        for ch in normalize_adapter_channels(&configured[platform.as_str()]) {
            if ids.insert(field(&ch, "id").unwrap_or_default().into()) {
                entries.push(ch)
            }
        }
        qualify_clashes(&mut entries, start);
        platforms[platform.as_str()] = Value::Array(entries);
    }
    apply_channel_aliases(&mut platforms, &read(&home.join("channel_aliases.json")));
    json!({"platforms":platforms,"updated_at":crate::cron::jobs_time::utc_iso(crate::cron::jobs_time::now_epoch())})
}
pub fn save_directory(home: &Path, directory: &Value) -> io::Result<()> {
    static SERIAL: AtomicU64 = AtomicU64::new(0);
    let tmp = home.join(format!(
        ".channel-directory-{}-{}",
        std::process::id(),
        SERIAL.fetch_add(1, Ordering::Relaxed)
    ));
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut out = options.open(&tmp)?;
    let result = (|| {
        out.write_all(directory.to_string().as_bytes())?;
        out.sync_all()?;
        drop(out);
        fs::rename(&tmp, home.join("channel_directory.json"))
    })();
    if result.is_err() {
        let _ = fs::remove_file(tmp);
    }
    result
}
pub fn load_directory(home: &Path) -> Value {
    let mut directory = read(&home.join("channel_directory.json"));
    if !directory["platforms"].is_object() {
        directory = json!({"platforms":{},"updated_at":null})
    }
    if let Some(map) = directory["platforms"].as_object_mut() {
        map.retain(|k, v| supported(k) && v.is_array())
    }
    apply_channel_aliases(
        &mut directory["platforms"],
        &read(&home.join("channel_aliases.json")),
    );
    directory
}
pub fn lookup_channel_type<'a>(
    directory: &'a Value,
    platform: &str,
    chat: &str,
) -> Option<&'a str> {
    if !supported(platform) {
        return None;
    }
    field(
        directory["platforms"][platform]
            .as_array()?
            .iter()
            .find(|v| v["id"] == chat)?,
        "type",
    )
}
pub fn resolve_channel_name<'a>(
    directory: &'a Value,
    platform: &str,
    name: &str,
) -> Option<&'a str> {
    if !supported(platform) {
        return None;
    }
    let entries = directory["platforms"][platform].as_array()?;
    if let Some(v) = entries.iter().find(|v| v["id"] == name.trim()) {
        return field(v, "id");
    }
    let q = normalize(name);
    if q.is_empty() {
        return None;
    }
    for prefix in [false, true] {
        let mut hits = entries.iter().filter(|v| {
            let channel = normalize(field(v, "name").unwrap_or_default());
            if prefix {
                channel.starts_with(&q)
            } else {
                channel == q || normalize(&label(v)) == q
            }
        });
        if let Some(item) = hits.next() {
            return if hits.next().is_none() {
                field(item, "id")
            } else {
                None
            };
        }
    }
    None
}
pub fn format_directory_for_display(directory: &Value) -> String {
    let mut out = vec![];
    for (p, entries) in directory["platforms"].as_object().into_iter().flatten() {
        if !supported(p) {
            continue;
        }
        out.push(p.to_owned());
        for v in entries.as_array().into_iter().flatten() {
            out.push(format!("  {p}:{}", label(v)))
        }
    }
    if out.is_empty() {
        "No messaging targets discovered.".into()
    } else {
        out.join("\n")
    }
}

pub fn matches_skip_session_discovery(value: &str) -> bool {
    matches!(value, "local" | "api_server" | "webhook")
}

pub fn prefix_slack_raw_id_prefixes(value: &str) -> bool {
    ["C0", "D0", "G0"]
        .iter()
        .any(|part| value.starts_with(part))
}

crate::native::inputs::fields! {
    Response {
        channels => [],
        error => "unknown",
        ok,
        response_metadata || {},
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        id,
        name => "",
    }
    Resp {
        channel => {},
        ok,
    }
    Session {
        chat_type => "dm",
        origin || {},
    }
}

pub const SLACK_DIRECTORY_WARNING_INTERVAL_SECONDS: usize = 3600;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Channel {
        guild,
        type_field ["type"],
    }
    ChInfo {
        is_im,
        name,
        name_normalized,
        user => "",
    }
    Raw {
        id || "",
        name,
        type_field ["type"] || "dm",
    }
}

crate::native::inputs::required! {
    Base {
        platforms,
    }
    Ch {
        guild,
        id,
        name,
    }
    Channel {
        name,
        type_field ["type"],
    }
    ChInfo {
        user,
    }
    Entry {
        id,
        name,
    }
    UserResp {
        user,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ChInfo {
        name_or_name_normalized ["name", "name_normalized"],
    }
    Origin {
        chat_name_or_user_name ["chat_name", "user_name"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ch {
        id,
        is_private,
        name,
        type_field ["type"],
    }
    Origin {
        chat_id,
        chat_name,
        chat_topic,
        platform,
        thread_id,
        user_name,
    }
    UserResp {
        ok,
    }
}

crate::native::inputs::edits! {
    Data {
        setdefault_platforms insert ["platforms"] => {},
    }
}

crate::native::inputs::assign! {
    Entry {
        set_name ["name"],
        set_type ["type"],
    }
    Platforms {
        set_discord ["discord"],
        set_slack ["slack"],
    }
}

crate::native::inputs::checks! {
    ChInfo {
        has_is_im ["is_im"] truthy,
    }
    Resp {
        has_ok ["ok"] truthy,
    }
    Response {
        has_ok ["ok"] truthy,
    }
    UserResp {
        has_ok ["ok"] truthy,
    }
}

crate::native::inputs::normalized! {
    Ch {
        guild_strip_lower ["guild"] trim_lower false false => "",
    }
    Raw {
        id_strip ["id"] trim true true => "",
    }
}
