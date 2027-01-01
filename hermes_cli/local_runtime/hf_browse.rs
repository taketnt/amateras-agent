//! GGUF metadata only. All remote access is explicitly authorized by the calling host.
use super::context_policy::HardwareBudget;
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fmt::Write,
    time::{Duration, Instant},
};
pub trait BrowseHost {
    /// Restrict requests to the authorized origin, including any redirects. No credentials.
    fn authorize(&self, url: &str) -> bool;
    fn get_json(&self, url: &str, user_agent: &str, timeout: Duration) -> Result<Value, String>;
}
#[derive(Debug, Clone)]
pub struct HFModelHit {
    pub repo: String,
    pub downloads: u64,
    pub likes: u64,
    pub updated: String,
    pub gated: bool,
}
#[derive(Debug, Clone)]
pub struct HFFileGroup {
    pub label: String,
    pub paths: Vec<String>,
    pub total_bytes: u64,
    pub fit: &'static str,
}
#[derive(Default)]
pub struct Browser {
    cache: BTreeMap<String, (Instant, Value)>,
}
fn quote(s: &str) -> String {
    let mut out = String::new();
    for c in s.bytes() {
        if c.is_ascii_alphanumeric() || b"_.~-/".contains(&c) {
            out.push(c as char);
        } else {
            let _ = write!(out, "%{c:02X}");
        }
    }
    out
}
pub(super) fn safe_relative(s: &str) -> bool {
    !s.contains(['\\', ':'])
        && !s.chars().any(char::is_control)
        && s.split('/').all(|x| !matches!(x, "" | "." | ".."))
}
fn num(v: &Value) -> u64 {
    v.as_u64().or_else(|| v.as_str()?.parse().ok()).unwrap_or(0)
}
impl Browser {
    fn get_json(&mut self, h: &dyn BrowseHost, url: String) -> Result<Value, String> {
        if !h.authorize(&url) {
            return Err("model metadata request denied".into());
        }
        let now = Instant::now();
        if let Some((stamp, v)) = self.cache.get(&url) {
            if stamp.elapsed() < Duration::from_secs(300) {
                return Ok(v.clone());
            }
        }
        let data = h.get_json(&url, "amateras-local-models", Duration::from_secs(15))?;
        if self.cache.len() >= 128 {
            let key = self
                .cache
                .iter()
                .min_by_key(|(_, v)| v.0)
                .map(|(k, _)| k.clone());
            if let Some(k) = key {
                self.cache.remove(&k);
            }
        }
        self.cache.insert(url, (now, data.clone()));
        Ok(data)
    }
    pub fn search_models(
        &mut self,
        h: &dyn BrowseHost,
        query: &str,
        limit: i64,
    ) -> Result<Vec<HFModelHit>, String> {
        let url=format!("https://huggingface.co/api/models?search={}&filter=gguf&sort=downloads&direction=-1&limit={}",quote(query.trim()),limit.clamp(1,50));
        let data = self.get_json(h, url)?;
        Ok(data
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| {
                let repo = v["id"].as_str()?;
                if !safe_relative(repo) || repo.to_ascii_lowercase().starts_with("nousresearch/") {
                    return None;
                }
                Some(HFModelHit {
                    repo: repo.into(),
                    downloads: num(&v["downloads"]),
                    likes: num(&v["likes"]),
                    updated: v["lastModified"].as_str().unwrap_or_default().into(),
                    gated: v["gated"] == true || v["gated"].as_str().is_some_and(|s| !s.is_empty()),
                })
            })
            .collect())
    }
    pub fn list_repo_tree(&mut self, h: &dyn BrowseHost, repo: &str) -> Result<Vec<Value>, String> {
        if !safe_relative(repo)
            || repo.split('/').count() > 2
            || repo.to_ascii_lowercase().starts_with("nousresearch/")
        {
            return Err("invalid or excluded repository".into());
        }
        let data = self.get_json(
            h,
            format!(
                "https://huggingface.co/api/models/{}/tree/main?recursive=true",
                quote(repo)
            ),
        )?;
        Ok(data
            .as_array()
            .into_iter()
            .flatten()
            .filter(|x| x.is_object())
            .cloned()
            .collect())
    }
    pub fn repo_files(
        &mut self,
        h: &dyn BrowseHost,
        repo: &str,
    ) -> Result<Vec<HFFileGroup>, String> {
        Ok(group_files(&self.list_repo_tree(h, repo)?))
    }
    pub fn priced_repo_files(
        &mut self,
        h: &dyn BrowseHost,
        repo: &str,
        budget: HardwareBudget,
    ) -> Result<Vec<HFFileGroup>, String> {
        let mut groups = self.repo_files(h, repo)?;
        for g in &mut groups {
            g.fit = rough_fit(g.total_bytes, budget);
        }
        Ok(groups)
    }
}
pub fn quant_label(name: &str) -> String {
    let upper = name.to_ascii_uppercase();
    for (i, _) in upper.char_indices() {
        let tail = &upper[i..];
        if tail
            .strip_prefix("IQ")
            .or_else(|| tail.strip_prefix('Q'))
            .is_some_and(|v| v.as_bytes().first().is_some_and(u8::is_ascii_digit))
        {
            return tail
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
        }
        for t in ["BF16", "F16", "F32"] {
            if tail.starts_with(t) {
                return t.into();
            }
        }
    }
    name.into()
}
pub(super) fn split_suffix(stem: &str) -> Option<(&str, u32)> {
    let n = stem.len().checked_sub(15)?;
    let suffix = stem.get(n..)?.strip_prefix('-')?;
    let (a, b) = suffix.split_once("-of-")?;
    if a.len() != 5 || b.len() != 5 || !a.bytes().chain(b.bytes()).all(|x| x.is_ascii_digit()) {
        return None;
    }
    Some((&stem[..n], a.parse().ok()?))
}
pub fn group_files(files: &[Value]) -> Vec<HFFileGroup> {
    let mut out = Vec::new();
    let mut splits: BTreeMap<String, Vec<(u32, String, u64)>> = BTreeMap::new();
    let mut order = Vec::new();
    for f in files {
        let Some(path) = f["path"].as_str().filter(|s| safe_relative(s)) else {
            continue;
        };
        let lower = path.to_ascii_lowercase();
        let Some(stem) = lower.strip_suffix(".gguf") else {
            continue;
        };
        if stem
            .rsplit('/')
            .next()
            .unwrap_or("")
            .split(['-', '_', '.'])
            .any(|s| matches!(s, "mmproj" | "dspark" | "mtp" | "draft"))
        {
            continue;
        }
        let size = num(&f["size"]);
        if let Some((s, n)) = split_suffix(stem) {
            let key = &path[..s.len()];
            if !splits.contains_key(key) {
                order.push(key.to_owned());
            }
            splits
                .entry(key.into())
                .or_default()
                .push((n, path.into(), size));
        } else {
            out.push(HFFileGroup {
                label: quant_label(path),
                paths: vec![path.into()],
                total_bytes: size,
                fit: "unknown",
            });
        }
    }
    for key in order {
        let mut parts = splits.remove(&key).unwrap_or_default();
        parts.sort();
        let size = parts.iter().fold(0u64, |s, p| s.saturating_add(p.2));
        out.push(HFFileGroup {
            label: quant_label(&key),
            paths: parts.into_iter().map(|p| p.1).collect(),
            total_bytes: size,
            fit: "unknown",
        });
    }
    out.sort_by_key(|g| std::cmp::Reverse(g.total_bytes));
    out
}
pub fn rough_fit(total_bytes: u64, b: HardwareBudget) -> &'static str {
    let need = total_bytes as u128 + (4u128 << 30);
    let v = b.usable_vram_bytes as u128;
    if need <= v {
        "fits-gpu"
    } else if need <= v + b.ram_available_bytes as u128 {
        "needs-ram"
    } else {
        "too-big"
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    HFModelHit {
        repo,
        downloads,
        likes,
        updated,
        gated,
    }
}

crate::native::patterns::compiled!(QUANT_PATTERN, r#"(?i)(?:IQ|Q)\d[_A-Z0-9]*|F16|BF16|F32"#);

crate::native::patterns::compiled!(SPLIT_PATTERN, r#"(?i)-(\d{5})-of-(\d{5})\.gguf$"#);

crate::native::patterns::compiled!(
    COMPANION_PATTERN,
    r#"(?i)(?:^|[-_.])(?:mmproj|dspark|mtp|draft)(?:[-_.]|$)"#
);

pub const TIMEOUT_S: usize = 15;
pub const ROUGH_KV_AND_OVERHEAD: u64 = 4 << 30;
pub const CACHE_TTL_S: usize = 300;
pub const CACHE_MAX: usize = 128;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn groups_shards_in_order() {
        let list = group_files(&[
            json!({"path":"s/M-Q4_K_M-00002-of-00002.gguf","size":7}),
            json!({"path":"s/M-Q4_K_M-00001-of-00002.gguf","size":2}),
            json!({"path":"mmproj-F16.gguf"}),
            json!({"path":"m.gguf","size":3}),
            json!({"path":"../x.gguf"}),
        ]);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].total_bytes, 9);
        assert_eq!(list[0].label, "Q4_K_M");
        assert!(list[0].paths[0].contains("00001"));
        assert_eq!(quote("x & y"), "x%20%26%20y");
    }
}
