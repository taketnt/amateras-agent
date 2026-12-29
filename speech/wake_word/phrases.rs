use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
pub fn wake_phrase_key(phrase: &str) -> String {
    let normalized: String = phrase
        .chars()
        .map(|c| match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            '\u{00ad}'
            | '\u{061c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}'
            | '\u{feff}' => ' ',
            _ => c,
        })
        .flat_map(char::to_lowercase)
        .collect();
    normalized
        .replace('ß', "ss")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
pub fn wake_display_key(phrase: &str) -> String {
    wake_phrase_key(phrase).to_uppercase().replace(' ', "_")
}
pub fn wake_on(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0),
        Value::String(s) => matches!(
            s.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        ),
        _ => false,
    }
}
#[derive(Clone)]
pub struct WakeAgent {
    pub name: String,
    pub phrase: String,
    pub enabled: bool,
    pub opted_out: bool,
    pub phrase_set: bool,
}
pub fn read_wake_agent(name: &str, config: &Value) -> WakeAgent {
    let section = &config["wake_word"];
    let phrase = section["phrase"].as_str().unwrap_or_default().trim();
    let enabled = wake_on(&section["enabled"]);
    WakeAgent {
        name: name.into(),
        enabled,
        opted_out: section.get("enabled").is_some() && !enabled,
        phrase_set: !phrase.is_empty(),
        phrase: if !phrase.is_empty() {
            phrase.into()
        } else if name == "default" {
            "hey amateras".into()
        } else {
            format!("hey {name}")
        },
    }
}
#[derive(Default)]
pub struct WakeRoutes {
    pub routes: BTreeMap<String, String>,
    pub taken: Vec<Value>,
}
pub fn wake_phrase_routes(own: &WakeAgent, agents: &[WakeAgent], routing: bool) -> WakeRoutes {
    let mut claims = vec![own];
    let mut seen = BTreeSet::from([own.name.as_str()]);
    if routing {
        for a in agents {
            if (a.enabled || a.name == "default" && !a.opted_out) && seen.insert(&a.name) {
                claims.push(a);
            }
        }
    }
    claims.sort_by_key(|a| {
        (
            !a.phrase_set,
            if a.name == "default" {
                0
            } else {
                1 + agents
                    .iter()
                    .position(|p| p.name == a.name)
                    .unwrap_or(agents.len())
            },
        )
    });
    let mut winners = BTreeMap::<String, String>::new();
    let mut out = WakeRoutes::default();
    for a in claims {
        let key = wake_phrase_key(&a.phrase);
        if key.is_empty() {
            continue;
        }
        let display = wake_display_key(&key);
        if let Some(first) = winners.get(&display) {
            out.taken
                .push(json!({"phrase":key,"profile":a.name,"reason":"taken_by","taken_by":first}));
        } else {
            winners.insert(display, a.name.clone());
            out.routes.insert(key, a.name.clone());
        }
    }
    out
}
