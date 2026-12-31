//! Non-secret local, remote and SSH connection registry metadata.
use crate::providers::base::hostname;
use serde_json::{json, Value};

pub const REGISTRY_VERSION: u64 = 2;
pub const LOCAL_CONNECTION_ID: &str = "local";
pub const REGISTRY_QUARANTINE_CAP: usize = 20;
pub const LABEL_MAX: usize = 64;
pub type Checked<T> = Result<T, &'static str>;

fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or_default().trim()
}

fn valid_name(s: &str) -> bool {
    s.len() <= 64
        && s.starts_with(|c: char| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.".contains(&b))
}

pub fn label_slug(label: &str) -> String {
    let slug = label
        .to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if slug.is_empty() {
        "connection".into()
    } else {
        slug.chars().take(48).collect()
    }
}

pub fn connection_id_for_label(label: &str, taken: &[Value]) -> String {
    let base = label_slug(label);
    let mut id = base.clone();
    let mut n = 2;
    while id == LOCAL_CONNECTION_ID || taken.iter().any(|c| c["id"] == id) {
        id = format!("{base}-{n}");
        n += 1;
    }
    id
}

pub fn unique_label(label: &str, taken: &[Value]) -> String {
    let base: String = label.trim().chars().take(LABEL_MAX - 4).collect();
    let mut name = base.clone();
    let mut n = 2;
    while taken
        .iter()
        .any(|c| field(c, "label").to_lowercase() == name.to_lowercase())
    {
        name = format!("{base} {n}");
        n += 1;
    }
    name
}

pub fn normalize_remote_base_url(raw: &str) -> Checked<String> {
    let value = raw.trim();
    let (scheme, tail) = value.split_once("://").unwrap_or(("http", value));
    let scheme = scheme.to_ascii_lowercase();
    let tail = tail
        .split(['?', '#'])
        .next()
        .unwrap_or_default()
        .trim_end_matches('/');
    if !matches!(scheme.as_str(), "http" | "https") || tail.contains(['@', '\\']) {
        return Err("invalid gateway URL");
    }
    let url = format!("{scheme}://{tail}");
    let host = hostname(&url).ok_or("invalid gateway URL")?;
    if host == "nousresearch.com" || host.ends_with(".nousresearch.com") {
        return Err("unsupported gateway");
    }
    let (authority, path) = tail.split_at(tail.find('/').unwrap_or(tail.len()));
    if authority.contains('%') || !authority.is_ascii() {
        return Err("invalid gateway authority");
    }
    let suffix = if scheme == "http" { ":80" } else { ":443" };
    let authority = authority
        .strip_suffix(suffix)
        .unwrap_or(authority)
        .to_ascii_lowercase();
    Ok(format!("{scheme}://{authority}{path}"))
}

pub fn normalize_ssh_config(entry: &Value) -> Checked<Value> {
    let raw = field(entry, "host");
    let raw = if raw.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("ssh ")) {
        raw[4..].trim()
    } else {
        raw
    };
    let (user, target) = raw.split_once('@').unwrap_or(("", raw));
    let user = if field(entry, "user").is_empty() {
        user
    } else {
        field(entry, "user")
    };
    let (host, parsed) = if let Some(ip) = target.strip_prefix('[') {
        let (ip, rest) = ip.split_once(']').ok_or("invalid SSH host")?;
        (
            ip,
            if rest.is_empty() {
                None
            } else {
                Some(rest.strip_prefix(':').ok_or("invalid SSH port")?)
            },
        )
    } else if target.matches(':').count() == 1 {
        let (host, port) = target.split_once(':').ok_or("invalid SSH host")?;
        (host, Some(port))
    } else {
        (target, None)
    };
    if host.is_empty()
        || host.starts_with('-')
        || host.ends_with('.')
        || host.contains(':') && host.parse::<std::net::Ipv6Addr>().is_err()
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
        || (!user.is_empty() && !valid_name(user))
        || host.eq_ignore_ascii_case("nousresearch.com")
        || host.to_ascii_lowercase().ends_with(".nousresearch.com")
    {
        return Err("invalid SSH target");
    }
    let port = match &entry["port"] {
        Value::Null => parsed.unwrap_or("22").parse::<u16>().ok(),
        Value::String(s) => s.trim().parse::<u16>().ok(),
        n => n.as_u64().and_then(|n| u16::try_from(n).ok()),
    }
    .filter(|p| *p > 0)
    .ok_or("invalid SSH port")?;
    let mut row = json!({"host":host});
    if !user.is_empty() {
        row["user"] = json!(user);
    }
    if port != 22 {
        row["port"] = json!(port);
    }
    for k in ["keyPath", "remoteAmaterasPath"] {
        let s = field(entry, k);
        if !s.is_empty() && !s.chars().any(char::is_control) {
            row[k] = json!(s);
        }
    }
    let profile = field(entry, "remoteProfile");
    if valid_name(profile) && !matches!(profile, "amateras" | "test" | "tmp" | "root" | "sudo") {
        row["remoteProfile"] = json!(profile);
    }
    Ok(row)
}

pub fn connection_dial_fields_changed(before: &Value, after: &Value) -> bool {
    [
        "kind",
        "url",
        "authMode",
        "host",
        "user",
        "port",
        "keyPath",
        "remoteAmaterasPath",
        "remoteProfile",
        "token",
        "headers",
    ]
    .iter()
    .any(|k| before[*k] != after[*k])
}

pub fn merge_connection_input(data: &Value, old: &Value) -> Value {
    let mut v = data.clone();
    if !v.is_object() || data["kind"] != old["kind"] {
        return v;
    }
    for key in [
        "url",
        "authMode",
        "host",
        "keyPath",
        "remoteAmaterasPath",
        "remoteProfile",
        "agentExec",
        "user",
        "port",
    ] {
        if matches!(key, "user" | "port") && !field(data, "host").is_empty() {
            continue;
        }
        if v.get(key).is_none() && old.get(key).is_some() {
            v[key] = old[key].clone();
        }
    }
    v
}

pub fn normalize_connection_input(data: &Value, rows: &[Value]) -> Checked<Value> {
    let label = field(data, "label");
    let kind = field(data, "kind");
    if label.is_empty() || label.chars().count() > LABEL_MAX || label.chars().any(char::is_control)
    {
        return Err("invalid label");
    }
    let id = match (kind, field(data, "id")) {
        ("local", _) => "local".to_owned(),
        (_, "local") => return Err("reserved id"),
        (_, "") => connection_id_for_label(label, rows),
        (_, id) if valid_name(id) => id.to_owned(),
        _ => return Err("invalid id"),
    };
    let mut row = match kind {
        "local" => json!({}),
        "remote" => json!({"url":normalize_remote_base_url(field(data,"url"))?,
            "authMode":if data["authMode"]=="oauth" {"oauth"} else {"token"}}),
        "ssh" => normalize_ssh_config(data)?,
        _ => return Err("unsupported connection kind"),
    };
    for old in rows.iter().filter(|r| r["id"] != id) {
        if field(old, "label").to_lowercase() == label.to_lowercase()
            || (kind == "remote" && field(old, "url").eq_ignore_ascii_case(field(&row, "url")))
            || (kind == "ssh"
                && old["kind"] == "ssh"
                && old["remoteProfile"] == row["remoteProfile"]
                && super::machine_notes::ssh_target(old)
                    .eq_ignore_ascii_case(&super::machine_notes::ssh_target(&row)))
        {
            return Err("duplicate connection");
        }
    }
    if kind == "ssh" && data["agentExec"] == true {
        if matches!(id.as_str(), "agent" | "user") {
            return Err("reserved device id");
        }
        row["agentExec"] = json!(true);
    }
    row["id"] = json!(id);
    row["label"] = json!(label);
    row["kind"] = json!(kind);
    Ok(row)
}

pub fn normalize_registry(raw: &Value) -> Value {
    let mut rows = Vec::<Value>::new();
    let mut quarantine = Vec::new();
    for item in raw["connections"].as_array().into_iter().flatten() {
        if item.is_null() || item == false || item == "" {
            continue;
        }
        let mut v = item.clone();
        if v.is_object() {
            let mut label = field(item, "label");
            if label.is_empty() {
                label = field(item, "host");
            }
            if label.is_empty() {
                label = field(item, "kind");
            }
            v["label"] = json!(unique_label(label, &rows));
            if rows.iter().any(|r| r["id"] == v["id"]) {
                v["id"] = Value::Null;
            }
        }
        match normalize_connection_input(&v, &rows) {
            Ok(row) if !rows.iter().any(|r| r["id"] == row["id"]) => rows.push(row),
            Err(reason) if quarantine.len() < REGISTRY_QUARANTINE_CAP => {
                quarantine.push(json!({"reason":reason}))
            }
            _ => {}
        }
    }
    if !rows.iter().any(|r| r["id"] == LOCAL_CONNECTION_ID) {
        rows.insert(
            0,
            json!({"id":"local","kind":"local","label":"This device"}),
        );
    }
    let valid = |key: &str| rows.iter().any(|r| r["id"] == raw[key]);
    let primary = if valid("primary") {
        field(raw, "primary")
    } else {
        "local"
    };
    let last = if valid("lastUsed") {
        field(raw, "lastUsed")
    } else {
        primary
    };
    let mut out = json!({"version":REGISTRY_VERSION,"primary":primary,"lastUsed":last,
        "connections":rows,"launchMode":if raw["launchMode"]=="last-used" {"last-used"} else {"primary"}});
    if !quarantine.is_empty() {
        out["quarantined"] = json!(quarantine);
    }
    out
}

crate::native::failure::named! {
    ConnectionStoreError: ["ValueError", "Exception"],
    ConnectionStoreBusy: ["RuntimeError", "Exception"],
}

pub fn matches_kinds(value: &str) -> bool {
    matches!(value, "local" | "remote" | "cloud" | "ssh")
}

crate::native::patterns::compiled!(
    HEADER_NAME_PATTERN,
    r#"\A(?:^[!#$%&'*+.^_`|~0-9A-Za-z-]+$)"#
);

crate::native::patterns::compiled!(SSH_OWNERSHIP_ID_PATTERN, r#"^[0-9a-f]{32}$"#);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_targets_without_credentials() {
        assert_eq!(
            normalize_remote_base_url("HTTPS://EXAMPLE.ORG:443/a/?x=1").unwrap(),
            "https://example.org/a"
        );
        assert!(normalize_remote_base_url("https://user@example.org").is_err());
        let s = normalize_ssh_config(&json!({"host":"ssh user@[::1]:2200"})).unwrap();
        assert_eq!(s, json!({"host":"::1","user":"user","port":2200}));
    }

    #[test]
    fn local_is_reserved_and_malformed_entries_are_bounded() {
        let reg = normalize_registry(&json!({"primary":"missing","connections":vec![json!(1);30]}));
        assert_eq!(reg["primary"], "local");
        assert_eq!(reg["quarantined"].as_array().unwrap().len(), 20);
        assert_eq!(reg["connections"][0]["id"], "local");
    }
}
