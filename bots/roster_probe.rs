//! Roster projection from profile-scoped, host-supplied metadata.
pub use crate::gateway::session_bot_outcome::NO_REPLY_MARKER;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
pub const BOT_CHAT_TITLE: &str = "Bot Chat";
pub const PROTOCOL_VERSION: u8 = 4;
const HEADING: &str = "## Messaging other agents";
const EPOCH: &str = "Capability epoch: ";
pub fn strip_legacy_protocol(text: &str) -> String {
    if !text.contains(HEADING) {
        return text.to_owned();
    }
    let mut omit = false;
    let mut lines = Vec::new();
    for line in text.lines() {
        if line.starts_with("## ") {
            omit = line.trim_end() == HEADING;
        }
        if !omit {
            lines.push(line);
        }
    }
    format!("{}\n", lines.join("\n").trim())
}
pub fn valid_name(name: &str) -> bool {
    name.len() <= 64
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}
pub fn alias_forms(name: &str) -> BTreeSet<String> {
    let mut slug = String::new();
    let mut collapsed = String::new();
    let mut gap = false;
    for c in name.trim().to_ascii_lowercase().chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') {
            if gap && !slug.is_empty() {
                slug.push('-');
            }
            gap = false;
            slug.push(c);
            collapsed.push(c);
        } else {
            gap = true
        }
    }
    [slug.trim_matches('-').to_owned(), collapsed]
        .into_iter()
        .filter(|s| {
            valid_name(s)
                && !matches!(
                    s.as_str(),
                    "all" | "everyone" | "user" | "default" | "amateras"
                )
        })
        .collect()
}
#[derive(Default)]
pub struct Roster {
    pub profiles: BTreeMap<String, Value>,
    pub peers: BTreeSet<String>,
    pub remote: Vec<Value>,
}
fn meta(p: &Value) -> &Value {
    &p["ui_meta"]["amateras-bots"]
}
fn field<'a>(p: &'a Value, k: &str) -> &'a str {
    p[k].as_str().unwrap_or("").trim()
}
pub fn profile_role(name: &str, p: &Value) -> String {
    let title = field(meta(p), "title");
    let mut display = field(p, "display_name");
    if display.eq_ignore_ascii_case(title) || display.eq_ignore_ascii_case(name) {
        display = ""
    }
    [display, title, field(p, "description")]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" — ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(160)
        .collect()
}
impl Roster {
    pub fn is_bot_mode_managed(&self) -> bool {
        self.profiles.values().any(|v| meta(v).is_object())
    }
    pub fn handle<'a>(&self, name: &'a str) -> &'a str {
        if name == "default"
            && !self
                .profiles
                .keys()
                .any(|s| s.eq_ignore_ascii_case("amateras"))
        {
            "amateras"
        } else {
            name
        }
    }
    pub fn local_alias_map(&self) -> BTreeMap<String, BTreeSet<String>> {
        let mut out = BTreeMap::<String, BTreeSet<String>>::new();
        for (name, p) in &self.profiles {
            if !valid_name(name) {
                continue;
            }
            for label in [field(meta(p), "title"), field(p, "display_name")] {
                for alias in alias_forms(label) {
                    out.entry(alias).or_default().insert(name.clone());
                }
            }
        }
        out
    }
    pub fn local_claims(&self, name: &str) -> BTreeSet<String> {
        let want = name.trim().to_ascii_lowercase();
        let exact: BTreeSet<_> = self
            .profiles
            .keys()
            .filter(|n| {
                valid_name(n)
                    && (n.eq_ignore_ascii_case(&want) || self.handle(n).eq_ignore_ascii_case(&want))
            })
            .cloned()
            .collect();
        if !exact.is_empty() {
            return exact;
        }
        let aliases = self.local_alias_map();
        alias_forms(&want)
            .iter()
            .filter_map(|key| aliases.get(key))
            .flatten()
            .cloned()
            .collect()
    }
    pub fn local_taken_forms(&self) -> BTreeSet<String> {
        let mut keys: BTreeSet<_> = self.local_alias_map().into_keys().collect();
        for k in self.profiles.keys() {
            keys.insert(k.to_ascii_lowercase());
            keys.insert(self.handle(k).to_ascii_lowercase());
        }
        keys.extend(self.peers.iter().cloned());
        keys
    }
    /// Supply the already redacted model/tool/skill capability surface.
    pub fn capability_fingerprint(&self, surface: &Value) -> String {
        let roles: Vec<_> = self
            .profiles
            .iter()
            .map(|(n, p)| (n, profile_role(n, p), meta(p).is_object()))
            .collect();
        let mut remote: Vec<_> = self
            .remote
            .iter()
            .map(|r| {
                (
                    field(r, "connection_id"),
                    field(r, "profile"),
                    field(r, "title"),
                )
            })
            .collect();
        remote.sort();
        let bytes = json!([PROTOCOL_VERSION, surface, roles, self.peers, remote]).to_string();
        format!("{:x}", Sha256::digest(bytes.as_bytes()))[..12].into()
    }
    pub fn get_bot_mode_protocol_section(&self, me: &str, surface: &Value) -> String {
        if !self.is_bot_mode_managed() || !self.profiles.contains_key(me) {
            return String::new();
        }
        let mut lines=vec![HEADING.into(),format!("{EPOCH}{}",self.capability_fingerprint(surface)),
            format!("You are @{}. Use message_agent for explicit requests. Reply directly to the sender in your final response. Respect {NO_REPLY_MARKER} and never repeat an uncertain delivery.",self.handle(me))];
        for (name, p) in &self.profiles {
            if name != me && valid_name(name) {
                lines.push(format!(
                    "- @{} — {}",
                    self.handle(name),
                    profile_role(name, p)
                ));
            }
        }
        for name in &self.peers {
            if valid_name(name) {
                lines.push(format!("- @{name}/default"));
            }
        }
        for form in super::relay::remote_target_forms(&self.remote, &self.local_taken_forms()) {
            lines.push(format!("- @{form}"));
        }
        lines.join("\n")
    }
}
fn epoch(prompt: &str) -> Option<&str> {
    prompt
        .lines()
        .filter_map(|s| s.strip_prefix(EPOCH))
        .find(|s| {
            s.len() == 12
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        })
}
pub fn has_bot_chat_epoch(prompt: &str) -> bool {
    epoch(prompt).is_some()
}
pub fn stored_prompt_capability_stale(prompt: &str, current: &str) -> bool {
    current != "unavailable" && epoch(prompt).is_some_and(|v| v != current)
}
pub fn stored_bot_chat_prompt_needs_upgrade(prompt: &str, enabled: bool) -> bool {
    enabled && !has_bot_chat_epoch(prompt)
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        context_length,
        supports_vision,
    }
    Cfg {
        skills,
        model,
        agent,
        platform_toolsets,
        mcp_servers,
    }
    SkillsCfg {
        disabled,
    }
    AgentCfg {
        disabled_toolsets,
    }
}

crate::native::patterns::compiled!(EPOCH_PATTERN, r#"(?m)^Capability epoch: ([0-9a-f]{12})$"#);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        description || "",
        display_name || "",
        ui_meta,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        platform_toolsets || {},
    }
    SkillsCfg {
        disabled || [],
    }
}

crate::native::inputs::required! {
    Row {
        connection_id,
        connection_label,
        description,
        title,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        disabled_toolsets,
    }
    Cfg {
        agent,
        mcp_servers,
        model,
        skills,
    }
    Doc {
        bot_peers,
    }
    ModelCfg {
        context_length,
    }
}

crate::native::inputs::assign! {
    Surface {
        set_chat_label ["chat_label"],
        set_disabled_skills ["disabled_skills"],
        set_disabled_toolsets ["disabled_toolsets"],
        set_mcp ["mcp"],
        set_model_capabilities ["model_capabilities"],
        set_peers ["peers"],
        set_platform_toolsets ["platform_toolsets"],
        set_protocol_version ["protocol_version"],
        set_remote_roster ["remote_roster"],
        set_roster ["roster"],
        set_roster_roles ["roster_roles"],
        set_skills ["skills"],
        set_soul ["soul"],
    }
}

crate::native::inputs::normalized! {
    Data {
        description_strip ["description"] trim true true => "",
        display_name_strip ["display_name"] trim true true => "",
    }
}
