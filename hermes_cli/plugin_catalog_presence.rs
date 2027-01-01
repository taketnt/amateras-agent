//! Desktop readiness for explicitly supplied, pinned manifest snapshots.
//! No fetch, installation, process start or network probe is performed.
use crate::amateras_platform::{
    declaration::{gpu_label, parse_declaration, Declaration},
    host::facts::Facts,
    resolver::{
        app::{AppHost, AppResolver},
        availability::availability,
        base::{Effort, Probeable, Resolver},
        core::LookupContext,
    },
};
use crate::tools::mcp::errors::{parse_liveness, Liveness};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_BYTES: usize = 256 * 1024;

#[derive(Debug, PartialEq)]
pub struct Presence {
    pub state: &'static str,
    pub sentence: String,
}

pub const UNKNOWN: Presence = Presence {
    state: "unknown",
    sentence: String::new(),
};

fn status(state: &'static str, sentence: String) -> Presence {
    Presence { state, sentence }
}

fn segment(s: &str) -> bool {
    !matches!(s, "" | "." | "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

pub fn raw_manifest_url(repo: &str, sha: &str, subdir: &str) -> Option<String> {
    let repo = repo.trim().strip_prefix("https://github.com/")?;
    let repo = repo.strip_suffix('/').unwrap_or(repo);
    let (owner, name) = repo.split_once('/')?;
    let name = name.strip_suffix(".git").unwrap_or(name);
    if !segment(owner)
        || !segment(name)
        || sha.len() != 40
        || !sha.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let sub = subdir.trim_matches('/');
    if !sub.is_empty() && !sub.split('/').all(segment) {
        return None;
    }
    let path = if sub.is_empty() {
        String::from("plugin.json")
    } else {
        format!("{sub}/plugin.json")
    };
    Some(format!(
        "https://raw.githubusercontent.com/{owner}/{name}/{sha}/{path}"
    ))
}

fn field<'a>(entry: &'a Value, key: &str) -> &'a str {
    entry[key].as_str().unwrap_or_default()
}

fn key(entry: &Value) -> Option<String> {
    raw_manifest_url(
        field(entry, "repo"),
        field(entry, "sha"),
        field(entry, "subdir"),
    )
}

#[derive(Default)]
pub struct Manifests(BTreeMap<String, Option<Value>>);

impl Manifests {
    /// Only pass content verified by the caller for this pin. Transient failures
    /// leave the key open for another explicitly provided snapshot.
    pub fn supply(&mut self, entry: &Value, code: u16, bytes: &[u8]) -> bool {
        let Some(url) = key(entry) else {
            return false;
        };
        if self.0.contains_key(&url) {
            return false;
        }
        let value = match code {
            404 => None,
            200 if bytes.len() <= MAX_BYTES => {
                let Ok(doc) = serde_json::from_slice::<Value>(bytes) else {
                    return false;
                };
                doc.is_object().then_some(doc)
            }
            _ => return false,
        };
        self.0.insert(url, value);
        true
    }
}

pub struct Catalog<'a> {
    pub entries: &'a [Value],
    pub manifests: &'a Manifests,
    pub facts: &'a Facts,
    pub context: &'a LookupContext,
    pub host: &'a dyn AppHost,
    pub interactive: bool,
    pub allow_probe: &'a dyn Fn(&Declaration, &Value) -> bool,
}

impl Catalog<'_> {
    fn server_presence(&self, decl: &Declaration, raw: &Value, title: &str) -> Presence {
        if !(self.allow_probe)(decl, raw) {
            return UNKNOWN;
        }
        let available = availability(decl, self.facts, self.context, self.host);
        let missing = |reason| status("missing_app", reason);
        let present = || status("present", String::new());
        match available.state {
            "missing_app" | "unsupported_os" => return missing(format!("needs {title}")),
            "unsupported_gpu" => {
                return missing(format!("needs {}", gpu_label(decl.required_gpu())))
            }
            "version_too_old" => {
                let found = available
                    .version
                    .map(|v| format!(" (found {v})"))
                    .unwrap_or_default();
                let min = available.min_version.unwrap_or_default();
                return missing(format!("needs {title} {min} or newer{found}"));
            }
            "available" => {}
            _ => return UNKNOWN,
        }
        if raw.is_null() {
            return present();
        }
        match parse_liveness(raw) {
            Ok(Liveness::Static) => present(),
            Ok(Liveness::InteractiveSession) if self.interactive => present(),
            Ok(Liveness::InteractiveSession) => status(
                "app_not_running",
                format!("{title} needs an interactive desktop session"),
            ),
            Ok(Liveness::ServerJson {
                path,
                url_field,
                token_field,
                pid_field,
            }) => {
                let Some(def) = decl.app_for(&self.facts.os_family) else {
                    return missing(format!("needs {title}"));
                };
                let mut definition = def.clone();
                definition.liveness_kind = "server_json".into();
                definition.liveness_path = path;
                definition.liveness_url_key = url_field;
                definition.liveness_token_key = token_field;
                definition.liveness_pid_key = pid_field;
                let resolver = AppResolver {
                    definition: &definition,
                    context: self.context,
                    host: self.host,
                };
                let loc = resolver.locate(self.context);
                if resolver.probe(&loc, Effort::Local, 0.0).running.value == Some(true) {
                    present()
                } else {
                    status("app_not_running", format!("{title} is not running"))
                }
            }
            Err(_) => UNKNOWN,
        }
    }

    pub fn presence(&self, entry: &Value) -> Presence {
        let Some(Some(manifest)) = key(entry).and_then(|k| self.manifests.0.get(&k)) else {
            return UNKNOWN;
        };
        let Some(servers) =
            manifest["extensions"]["com.nousresearch.hermes"]["servers"].as_object()
        else {
            return UNKNOWN;
        };
        let mut parsed = Vec::new();
        for (name, row) in servers {
            if !row.is_object() || !(row["liveness"].is_null() || row["liveness"].is_object()) {
                return UNKNOWN;
            }
            if row.get("app").is_none() && row.get("requires").is_none() {
                if row.get("liveness").is_some() {
                    return UNKNOWN;
                }
                continue;
            }
            let Ok(decl) = parse_declaration(name, &row["app"], &row["requires"]) else {
                return UNKNOWN;
            };
            parsed.push((decl, &row["liveness"]));
        }
        parsed
            .iter()
            .map(|(d, live)| self.server_presence(d, live, title(entry)))
            .min_by_key(|p| match p.state {
                "missing_app" => 0,
                "app_not_running" => 1,
                "present" => 2,
                _ => 3,
            })
            .unwrap_or(UNKNOWN)
    }

    fn supported(&self, entry: &Value) -> bool {
        let Some(platforms) = entry["platforms"].as_array() else {
            return entry["platforms"].is_null();
        };
        platforms.is_empty()
            || platforms.iter().any(|p| {
                let os = p.as_str().unwrap_or_default().to_lowercase();
                let os = match os.as_str() {
                    "macos" => "darwin",
                    "windows" => "win32",
                    value => value,
                };
                self.facts.os_family == os
            })
    }

    fn onboarding(&self) -> Vec<&Value> {
        self.entries
            .iter()
            .filter(|e| e["onboarding"] == true && self.supported(e))
            .collect()
    }

    pub fn onboarding_names(&self) -> Vec<String> {
        self.onboarding()
            .into_iter()
            .map(|e| field(e, "name").to_owned())
            .collect()
    }

    pub fn onboarding_entries(&self) -> Vec<Value> {
        self.onboarding().into_iter()
            .map(|e| {
                let p = self.presence(e);
                json!({
                    "name":e["name"],"title":title(e),"description":first_sentence(field(e,"description")),
                    "tier":e["tier"],"platforms":e["platforms"].as_array().cloned().unwrap_or_default(),
                    "app_state":p.state,"sentence":p.sentence,
                })
            })
            .collect()
    }

    pub fn presence_for(&self, names: &[&str]) -> Vec<Value> {
        let entries: BTreeMap<_, _> = self.entries.iter().map(|e| (field(e, "name"), e)).collect();
        let mut seen = BTreeSet::new();
        names
            .iter()
            .copied()
            .filter(|name| seen.insert(*name))
            .filter_map(|name| entries.get(name).copied())
            .filter(|e| self.supported(e))
            .map(|e| {
                let p = self.presence(e);
                json!({
                    "name":e["name"],"title":title(e),"state":p.state,"sentence":p.sentence,
                    "disclosure":disclosure(field(e,"description")),
                })
            })
            .collect()
    }
}

fn title(entry: &Value) -> &str {
    entry["title"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| field(entry, "name"))
}

pub fn first_sentence(text: &str) -> String {
    let s = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some((head, _)) = s.split_once(". ") {
        return format!("{head}.");
    }
    s
}

pub fn disclosure(text: &str) -> String {
    for (index, _) in text.match_indices("Disclosure") {
        if text[..index]
            .chars()
            .next_back()
            .is_some_and(|c| c.is_alphanumeric() || c == '_')
        {
            continue;
        }
        let tail = text[index + "Disclosure".len()..].trim_start();
        if let Some(content) = tail.strip_prefix(':').or_else(|| tail.strip_prefix('—')) {
            return first_sentence(content);
        }
    }
    String::new()
}

crate::native::patterns::compiled!(
    GITHUB_PATTERN,
    r#"^https://github\.com/([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+?)(?:\.git)?/?$"#
);

crate::native::patterns::compiled!(DISCLOSURE_PATTERN, r#"\bDisclosure\s*[:\x{2014}]\s*(.+)"#);

pub const TIMEOUT: f64 = 5.0;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        extensions || {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_manifest_and_transient_failure() {
        let repo = "https://github.com/example/app.git";
        let sha = "a".repeat(40);
        let entry = json!({"repo":repo,"sha":sha,"subdir":"/one/"});
        assert!(key(&entry).unwrap().ends_with("/one/plugin.json"));
        assert!(raw_manifest_url(repo, &sha, "../bad").is_none());
        assert!(raw_manifest_url(repo, "main", "").is_none());
        let mut manifests = Manifests::default();
        assert!(!manifests.supply(&entry, 503, b""));
        assert!(manifests.supply(&entry, 404, b""));
        assert!(!manifests.supply(&entry, 200, b"{}"));
    }

    #[test]
    fn summary_and_disclosure() {
        assert_eq!(first_sentence(" first\n sentence. more"), "first sentence.");
        assert_eq!(disclosure("xDisclosure: no"), "");
        assert_eq!(
            disclosure("Note. Disclosure — Read this. Or more."),
            "Read this."
        );
    }
}
