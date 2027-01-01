//! Local release metadata and per-install channel selection. No network I/O.
use super::{
    config_strict_read::{require_readable_strict_config, StrictReadCache},
    update_contract::is_commit_build,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const CHANNEL_MAIN: &str = "main";
pub const CHANNEL_STABLE: &str = "stable";
pub const CHANNEL_CANARY: &str = "canary";

fn valid_core(core: &str) -> bool {
    let parts: Vec<_> = core.split('.').collect();
    parts.len() == 3
        && parts[0].len() <= 3
        && parts.iter().all(|s| {
            !s.is_empty()
                && (s.len() == 1 || !s.starts_with('0'))
                && s.bytes().all(|b| b.is_ascii_digit())
        })
}

fn valid_stamp(s: &str) -> bool {
    s.len() == 16
        && s.starts_with("20")
        && s.bytes().enumerate().all(|(idx, b)| match idx {
            8 => b == b'T',
            15 => b == b'Z',
            _ => b.is_ascii_digit(),
        })
}

fn parse_tag(tag: &str) -> Option<(&str, &str, &str)> {
    let tag = tag.trim();
    if let Some(core) = tag.strip_prefix('v') {
        return valid_core(core).then_some((CHANNEL_STABLE, core, ""));
    }
    let (kind, tail) = tag.split_once('.')?;
    let (stamp, core) = tail.split_once("-v")?;
    (matches!(kind, "canary" | "commit") && valid_stamp(stamp) && valid_core(core))
        .then_some((kind, core, stamp))
}

pub fn tag_kind(tag: &str) -> Option<&str> {
    parse_tag(tag).map(|p| p.0)
}
pub fn tag_core(tag: &str) -> Option<&str> {
    parse_tag(tag).map(|p| p.1)
}
pub fn is_canary_tag(tag: &str) -> bool {
    tag_kind(tag) == Some(CHANNEL_CANARY)
}
pub fn is_commit_tag(tag: &str) -> bool {
    tag_kind(tag) == Some("commit")
}
pub fn canary_timestamp(tag: &str) -> Option<&str> {
    parse_tag(tag).filter(|p| p.0 == "canary").map(|p| p.2)
}
pub fn commit_timestamp(tag: &str) -> Option<&str> {
    parse_tag(tag).filter(|p| p.0 == "commit").map(|p| p.2)
}

pub fn published_canary_timestamp(tag: &str) -> Option<&str> {
    canary_timestamp(tag).or_else(|| {
        let (core, stamp) = tag.trim().strip_prefix('v')?.split_once("+canary.")?;
        (valid_core(core) && valid_stamp(stamp)).then_some(stamp)
    })
}

pub fn release_version(tag: &str) -> Option<String> {
    let (kind, core, stamp) = parse_tag(tag)?;
    Some(if stamp.is_empty() {
        core.into()
    } else {
        format!("{core}+{kind}.{stamp}")
    })
}

pub fn published_release_version(tag: &str) -> Option<String> {
    release_version(tag).or_else(|| {
        published_canary_timestamp(tag)?;
        Some(tag.trim().strip_prefix('v')?.into())
    })
}

pub fn artifact_version(version: &str) -> String {
    version.replace('+', "_")
}

fn dated_tag(kind: &str, version: &str, date: &str) -> Result<String, String> {
    let core = version.strip_prefix('v').unwrap_or(version);
    if !valid_core(core) || !valid_stamp(date) {
        return Err("Invalid version or UTC timestamp".into());
    }
    Ok(format!("{kind}.{date}-v{core}"))
}

pub fn canary_tag_for_date(version: &str, date: &str) -> Result<String, String> {
    dated_tag("canary", version, date)
}

pub fn commit_tag_for_date(version: &str, date: &str) -> Result<String, String> {
    dated_tag("commit", version, date)
}

pub fn validate_name(name: &str) -> Result<&str, String> {
    let reserved = matches!(name, "con" | "prn" | "aux" | "nul")
        || matches!(
            name.as_bytes(),
            [b'c', b'o', b'm', b'1'..=b'9'] | [b'l', b'p', b't', b'1'..=b'9']
        );
    if reserved
        || name.len() > 32
        || !name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
    {
        return Err("Invalid channel name".into());
    }
    Ok(name)
}

pub fn install_id(root: &Path) -> Result<String, String> {
    let canonical = root
        .canonicalize()
        .map_err(|_| "Install root unavailable")?;
    let text = canonical.to_str().ok_or("Invalid install path")?;
    Ok(format!("{:x}", Sha256::digest(text.as_bytes()))[..16].to_owned())
}

pub fn channel_config_path(home: &Path) -> PathBuf {
    let root = home
        .parent()
        .filter(|p| p.file_name().is_some_and(|s| s == "profiles"))
        .and_then(Path::parent)
        .unwrap_or(home);
    root.join("config.yaml")
}

pub fn read_channel_config(
    home: &Path,
    cache: &StrictReadCache,
    parse: impl FnOnce(&str) -> Result<Value, String>,
) -> Result<Value, String> {
    require_readable_strict_config(cache, &channel_config_path(home), parse)
}

pub fn channel_record(config: &Value, root: &Path) -> Result<Value, String> {
    let key = install_id(root)?;
    Ok(config["update"]["installs"]
        .get(key.as_str())
        .filter(|r| r.is_object())
        .cloned()
        .unwrap_or_else(|| json!({})))
}

pub fn tracks_official_origin(git_config: &str) -> bool {
    let mut origin = false;
    for line in git_config
        .trim_start_matches('\u{feff}')
        .lines()
        .map(str::trim)
    {
        if line.starts_with('[') {
            origin = line == "[remote \"origin\"]";
        } else if origin {
            if let Some(("url", value)) =
                line.split_once('=').map(|(key, v)| (key.trim(), v.trim()))
            {
                let url = value.to_ascii_lowercase();
                return [
                    "https://github.com/",
                    "git@github.com:",
                    "ssh://git@github.com/",
                ]
                .iter()
                .filter_map(|prefix| url.strip_prefix(*prefix))
                .any(|repo| {
                    matches!(
                        repo.strip_suffix('/').unwrap_or(repo),
                        "taketnt/amateras-agent" | "taketnt/amateras-agent.git"
                    )
                });
            }
        }
    }
    false
}

fn packaged(stamp: &Value) -> bool {
    matches!(
        stamp["payload"].as_str(),
        Some("bundled" | "light" | "runtime")
    ) || matches!(
        stamp["updateMechanism"].as_str(),
        Some("electron-updater" | "app-installer" | "microsoft-store")
    )
}

pub fn default_channel(stamp: &Value, official: bool) -> Result<&str, String> {
    if !packaged(stamp) {
        return Ok(if official {
            CHANNEL_STABLE
        } else {
            CHANNEL_MAIN
        });
    }
    if stamp["source"] == "channel-build" {
        return validate_name(
            stamp["channelBuild"]["channel"]
                .as_str()
                .ok_or("Missing subscription")?,
        );
    }
    Ok(
        if is_canary_tag(stamp["tag"].as_str().unwrap_or_default()) {
            CHANNEL_CANARY
        } else {
            CHANNEL_STABLE
        },
    )
}

pub fn rides_default_channel(record: &Value, channel: &str, stamp: &Value, official: bool) -> bool {
    record["channel"].is_null() && default_channel(stamp, official) == Ok(channel)
}

pub fn resolve_update_channel(
    record: &Value,
    stamp: &Value,
    official: bool,
) -> Result<String, String> {
    let channel = if packaged(stamp) || record["channel"].is_null() {
        default_channel(stamp, official)?
    } else {
        validate_name(record["channel"].as_str().ok_or("Invalid subscription")?)?
    };
    Ok(channel.into())
}

/// Edit a validated document under the caller's local config write lock.
/// A retired channel may change only the record observed at selection time.
pub fn set_install_channel(
    config: &mut Value,
    root: &Path,
    stamp: &Value,
    channel: &str,
    expected: Option<&Value>,
) -> Result<bool, String> {
    validate_name(channel)?;
    if is_commit_build(root)
        || stamp["source"] == "commit-build"
        || packaged(stamp)
        || stamp["updateMechanism"] == "external"
    {
        return Err("Channels are managed by the distributor".into());
    }
    let key = install_id(root)?;
    let path = root.to_str().ok_or("Invalid install path")?;
    let update = &config["update"];
    let records = &update["installs"];
    let current = &records[key.as_str()];
    if !config.is_object()
        || [update, records, current]
            .iter()
            .any(|v| !v.is_null() && !v.is_object())
    {
        return Err("Invalid update configuration".into());
    }
    let mut row = current.as_object().cloned().unwrap_or_default();
    if expected.is_some_and(|v| v.as_object() != Some(&row)) {
        return Ok(false);
    }
    row.insert("channel".into(), channel.into());
    row.insert("path".into(), path.into());
    config["update"]["installs"][key.as_str()] = Value::Object(row);
    Ok(true)
}

pub fn adopt_retired_channel(
    config: &mut Value,
    root: &Path,
    stamp: &Value,
    request: &Value,
) -> Result<bool, String> {
    let retirement = &request["channel_retirement"];
    if retirement.is_null() {
        return Ok(false);
    }
    if request["source"].as_str().map(Path::new) != Some(root) {
        return Err("Install changed".into());
    }
    set_install_channel(
        config,
        root,
        stamp,
        retirement["destination"]
            .as_str()
            .ok_or("Missing destination")?,
        Some(&retirement["original"]),
    )
}

pub fn stale_channel_records(config: &Value, installs: &Path) -> Vec<(String, &'static str)> {
    let mut rows = Vec::new();
    for (key, row) in config["update"]["installs"]
        .as_object()
        .into_iter()
        .flatten()
    {
        if !row.is_object() || key.len() != 16 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
            continue;
        }
        if let Some(path) = row["path"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(Path::new)
        {
            if !path.exists() {
                rows.push((key.clone(), "missing"));
                continue;
            }
            if install_id(path).as_ref() != Ok(key) {
                rows.push((key.clone(), "replaced"));
                continue;
            }
        }
        if !installs.join(key).join("facts.json").is_file() {
            rows.push((key.clone(), "unclaimed"));
        }
    }
    rows
}

crate::hermes_cli::config::readers! {
    Config {
        update,
    }
    UpdateCfg {
        installs,
    }
}

crate::native::inputs::fields! {
    Request {
        channel,
        channel_retirement,
        identity,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        channel,
        path,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Existing {
        update,
    }
    Stamp {
        channel_build ["channelBuild"],
        payload,
        source,
        tag,
        update_mechanism ["updateMechanism"],
    }
}

crate::native::inputs::required! {
    Match {
        core,
        kind,
        stamp,
    }
    Request {
        home,
        source,
    }
    Retirement {
        destination,
        original,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        update,
    }
    UpdateCfg {
        installs,
    }
}

crate::native::inputs::assign! {
    NewRecord {
        set_channel ["channel"],
        set_path ["path"],
    }
}

crate::native::inputs::checks! {
    Record {
        channel_is_null ["channel"] eq => null,
    }
    Stamp {
        source_is_channel_build ["source"] eq => "channel-build",
        update_mechanism_is_external ["updateMechanism"] eq => "external",
        update_mechanism_is_microsoft_store ["updateMechanism"] eq => "microsoft-store",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_canary_is_read_only() {
        let tag = canary_tag_for_date("v1.2.3", "20260102T030405Z").unwrap();
        let legacy = format!("v{}", release_version(&tag).unwrap());
        assert_eq!(published_release_version(&legacy), release_version(&tag));
        assert!(!is_canary_tag(&legacy));
        assert!(tag_kind("v1.02.3").is_none());
        assert!(tag_kind("v2026.1.1").is_none());
    }

    #[test]
    fn packaged_subscription_cannot_be_overridden() {
        let stamp =
            json!({"payload":"runtime","source":"channel-build","channelBuild":{"channel":"qa-1"}});
        assert_eq!(
            resolve_update_channel(&json!({"channel":"main"}), &stamp, false).unwrap(),
            "qa-1"
        );
        assert!(validate_name("com9").is_err());
        assert!(validate_name("qa--1").is_err());
        assert!(tracks_official_origin(
            "[remote \"origin\"]\nurl = git@github.com:taketnt/amateras-agent.git"
        ));
    }
}
