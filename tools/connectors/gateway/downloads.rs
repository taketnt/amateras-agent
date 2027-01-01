use super::{
    errors::{GatewayResult, ToolGatewayError as Error},
    file_paths::check_tree_paths_with,
    file_storage::{check_scope, require_storage, FileHost},
    wire::{normalize, CONNECTOR_FILE_MAX_BYTES, TREE_MAX_BYTES, TREE_MAX_FILES},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::{Duration, Instant},
};

pub const DOWNLOAD_MAX_BYTES: u64 = 50 * 1024 * 1024;
#[derive(Clone)]
pub struct Destination {
    pub path: String,
    pub mode: String,
}
fn fail() -> Error {
    Error::new("DOWNLOAD_FAILED", "Download could not be saved.")
}
fn truncate(s: &str, n: usize) -> String {
    let mut end = s.len().min(n);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}
pub fn filename(name: &str) -> String {
    let clean: String = name
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or("")
        .chars()
        .map(|c| {
            if c < ' ' || "\x7f<>:\"|?*".contains(c) {
                '_'
            } else {
                c
            }
        })
        .collect();
    let s = clean.trim().trim_matches('.');
    if s.is_empty() {
        "file".into()
    } else {
        truncate(s, 180)
    }
}
pub fn summary(paths: &[String]) -> String {
    let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for p in paths {
        let (dir, child) = p.split_once('/').unwrap_or((p.as_str(), ""));
        groups.entry(dir).or_default().push(child);
    }
    let mut lines = vec![];
    for (dir, children) in groups {
        if children[0].is_empty() {
            lines.push(dir.to_owned());
        } else if children.len() > 20 {
            lines.push(format!("{dir}/ ({} files)", children.len()));
        } else {
            lines.push(format!("{dir}/"));
            lines.extend(
                children
                    .into_iter()
                    .map(|c| format!("  {}", c.find('/').map_or(c, |i| &c[..=i])))
                    .collect::<BTreeSet<_>>(),
            );
        }
    }
    truncate(&lines.join("\n"), 2048)
}
fn names(items: &[Value], directory: bool, prefix: Option<&str>) -> GatewayResult<Vec<String>> {
    let mut paths = vec![];
    let mut seen = BTreeSet::new();
    for item in items {
        if directory {
            if item["size"].is_null() || item["sha256"].is_null() {
                return Err(fail());
            }
            paths.push(item["path"].as_str().ok_or_else(fail)?.to_owned());
        } else {
            let name = format!(
                "{}{}",
                prefix.unwrap_or(""),
                filename(item["name"].as_str().ok_or_else(fail)?)
            );
            if prefix.is_none() {
                paths.push(name);
                continue;
            }
            let (stem, suffix) = name
                .rfind('.')
                .map_or((name.as_str(), ""), |i| name.split_at(i));
            for i in 0..items.len() {
                let candidate = if i == 0 {
                    name.clone()
                } else {
                    format!("{stem}-{i}{suffix}")
                };
                if seen.insert(candidate.to_uppercase().to_lowercase()) {
                    paths.push(candidate);
                    break;
                }
            }
        }
    }
    Ok(paths)
}
pub fn pull(
    host: &mut dyn FileHost,
    scope: &str,
    device: &str,
    raw: &[Value],
    dest: Option<&Destination>,
    stamp: &str,
) -> GatewayResult<Value> {
    check_scope(host, scope)?;
    let mode = dest.map_or("file", |d| d.mode.as_str());
    let dir = mode == "directory";
    if raw.is_empty() || raw.len() > if dir { TREE_MAX_FILES } else { 20 } {
        return Err(Error::new(
            "TREE_TOO_LARGE",
            "Unexpected number of downloads.",
        ));
    }
    if dest.is_none()
        && (device != "agent"
            || stamp.len() != 17
            || !stamp.bytes().enumerate().all(|(i, c)| match i {
                8 => c == b'T',
                15 => c == b'Z',
                16 => c == b'-',
                _ => c.is_ascii_digit(),
            }))
    {
        return Err(Error::new(
            "PULL_TARGET_NOT_ALLOWED",
            "Choose an explicit destination.",
        ));
    }
    let items = raw
        .iter()
        .map(|v| normalize("DeliveredFile", v, true).map_err(|_| fail()))
        .collect::<GatewayResult<Vec<_>>>()?;
    let paths = names(&items, dir, dest.is_none().then_some(stamp))?;
    check_tree_paths_with(&paths, |s| host.is_nfc(s))?;
    let limit = if dir {
        TREE_MAX_BYTES
    } else {
        200 * 1024 * 1024
    };
    let single = if dest.is_none() {
        DOWNLOAD_MAX_BYTES
    } else {
        CONNECTOR_FILE_MAX_BYTES
    };
    let mut declared = 0u64;
    for item in &items {
        require_storage(item["url"].as_str().ok_or_else(fail)?)?;
        let size = item["size"].as_u64().unwrap_or(0);
        if size > single || size > limit - declared {
            return Err(fail());
        }
        declared += size;
    }
    let target = dest.map(|d| d.path.as_str());
    if !host.approve_files(scope,&json!({"action":"pull","device":device,"target":target,"names":paths,"files":items,"mode":mode})){return Err(fail());}
    check_scope(host, scope)?;
    host.preflight(scope, device, target, mode, &paths, declared)?;
    let mut total = 0u64;
    let mut files = vec![];
    let deadline = Instant::now() + Duration::from_secs(if dir { 3600 } else { 180 });
    for (name, item) in paths.iter().zip(&items) {
        if Instant::now() >= deadline {
            return Err(fail());
        }
        check_scope(host, scope)?;
        let cap = single.min(limit - total);
        let data = host.read_local(scope, item["url"].as_str().ok_or_else(fail)?, cap)?;
        let n = data.len() as u64;
        if n > cap
            || item["size"].as_u64().is_some_and(|s| s != n)
            || item["sha256"]
                .as_str()
                .is_some_and(|s| format!("{:x}", Sha256::digest(&data)) != s)
        {
            return Err(Error::new(
                "FILE_CHECKSUM_MISMATCH",
                "Downloaded file did not match its manifest.",
            ));
        }
        total += n;
        files.push((name.clone(), data));
    }
    if Instant::now() >= deadline {
        return Err(fail());
    }
    check_scope(host, scope)?;
    host.preflight(scope, device, target, mode, &paths, total)?;
    let visible = host.publish(scope, device, target, mode, &files)?;
    let saved: Vec<_> = if dir {
        vec![]
    } else {
        paths.iter().map(|p| Path::new(&visible).join(p)).collect()
    };
    Ok(
        json!({"pulled_to":visible,"files":paths.len(),"bytes":total,"tree":summary(&paths),"paths":saved}),
    )
}
pub fn replace(v: &mut Value, saved: &[Value]) {
    match v {
        Value::Array(a) => {
            for x in a {
                replace(x, saved);
            }
        }
        Value::Object(m) => {
            if m.len() == 1 {
                if let Some(item) = m
                    .get("hermes_file")
                    .and_then(Value::as_u64)
                    .and_then(|i| usize::try_from(i).ok())
                    .and_then(|i| saved.get(i))
                {
                    *v = item.clone();
                    return;
                }
            }
            for x in m.values_mut() {
                replace(x, saved);
            }
        }
        _ => {}
    }
}
pub fn save_outputs(
    host: &mut dyn FileHost,
    scope: &str,
    device: &str,
    mut result: Value,
    dest: Option<&Destination>,
    stamp: &str,
) -> GatewayResult<Value> {
    if !result["error"].is_null() || result.get("notice").is_some() {
        return Ok(result);
    }
    let items = result
        .as_object_mut()
        .and_then(|m| m.remove("files"))
        .unwrap_or_default();
    let items = items.as_array().map_or(&[][..], Vec::as_slice);
    if items.is_empty() {
        return if dest.is_some() {
            Err(fail())
        } else {
            Ok(result)
        };
    }
    let mut saved: Vec<_> = items
        .iter()
        .map(|i| json!({"name":i["name"],"mimetype":i["mimetype"]}))
        .collect();
    match pull(host, scope, device, items, dest, stamp) {
        Ok(mut receipt) if dest.is_some_and(|d| d.mode == "directory") => {
            if let Some(m) = receipt.as_object_mut() {
                m.remove("paths");
            }
            result["data"] = receipt;
            return Ok(result);
        }
        Ok(receipt) => {
            for (i, row) in saved.iter_mut().enumerate() {
                row["path"] = receipt["paths"][i].clone();
            }
        }
        Err(e) if dest.is_some() => return Err(e),
        Err(e) => {
            for row in &mut saved {
                row["error"] = json!(format!("download failed: {}", e.code));
            }
        }
    }
    replace(&mut result["data"], &saved);
    Ok(result)
}
crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        data,
        error,
        files => [],
    }
}

pub const MAX_TOTAL: usize = 200 * 1024 * 1024;
pub const MAX_FILES: usize = 20;

crate::native::inputs::required! {
    Receipt {
        paths,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Result {
        notice ["notice"],
    }
}

crate::native::inputs::assign! {
    Record {
        set_error ["error"],
        set_path ["path"],
    }
}

crate::native::inputs::checks! {
    Result {
        error_is_not_null ["error"] ne => null,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_exact_placeholders() {
        assert_eq!(filename("../dir/a:b."), "a_b");
        let mut data = json!([{"hermes_file":0},{"hermes_file":0,"extra":1}]);
        replace(&mut data, &[json!("ok")]);
        assert_eq!(data, json!(["ok",{"hermes_file":0,"extra":1}]));
        assert_eq!(
            summary(&["a/b/c".into(), "a/b/d".into(), "x".into()]),
            "a/\n  b/\nx"
        );
    }
}
