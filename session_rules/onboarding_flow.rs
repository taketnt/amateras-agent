//! Pure transitions for first-run setup. The caller supplies facts, events and time.
use super::onboarding_first_tasks::{card_options, pick_error, FIXED_ID, OWN_ID};
use serde_json::{json, Map, Value};

pub const CARD_TIMEOUT_S: u64 = 300;
pub const MAX_PLUGINS: usize = 5;
pub const BEATS: [&str; 7] = [
    "name",
    "theme",
    "layout",
    "connectors",
    "plugins",
    "tour",
    "build",
];

#[derive(Clone)]
pub struct Facts {
    pub os: String,
    pub arch: String,
    pub machine_kind: String,
    pub nvidia_platform: Option<String>,
    pub facts_source: String,
    pub locale: Option<String>,
    pub plugins: Vec<String>,
    pub tours: bool,
    pub full_name: Option<String>,
}
impl Facts {
    pub fn new(os: &str) -> Self {
        Self {
            os: os.into(),
            arch: String::new(),
            machine_kind: "computer".into(),
            nvidia_platform: None,
            facts_source: "local".into(),
            locale: None,
            plugins: vec![],
            tours: true,
            full_name: None,
        }
    }
    pub fn stored(&self) -> Value {
        json!({"os":self.os,"arch":self.arch,"machine_kind":self.machine_kind,"nvidia_platform":self.nvidia_platform,"facts_source":self.facts_source,"locale":self.locale,"plugins":self.plugins,"tours":self.tours})
    }
    pub fn from_stored(v: &Value) -> Option<Self> {
        let mut facts = Self::new(v["os"].as_str()?);
        facts.arch = v["arch"].as_str().unwrap_or_default().into();
        facts.machine_kind = v["machine_kind"].as_str().unwrap_or("computer").into();
        facts.facts_source = v["facts_source"].as_str().unwrap_or("local").into();
        facts.nvidia_platform = v["nvidia_platform"].as_str().map(String::from);
        facts.locale = v["locale"].as_str().map(String::from);
        facts.plugins = v["plugins"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| s.as_str().map(String::from))
            .collect::<Option<_>>()?;
        facts.tours = v["tours"].as_bool().unwrap_or(true);
        Some(facts)
    }
}

pub enum Event<'a> {
    Shown {
        beat: &'a str,
        tool_call_id: &'a str,
        options: &'a Value,
        suggest: &'a Value,
    },
    Answered {
        beat: &'a str,
        answer: &'a Value,
        said: &'a str,
    },
    Wrote {
        beat: &'a str,
        present: &'a Value,
    },
    TimedOut {
        beat: &'a str,
        present: &'a Value,
    },
    Recorded {
        beat: &'a str,
        value: &'a str,
        present: &'a Value,
    },
    Skipped {
        beat: &'a str,
        present: &'a Value,
    },
    End {
        outcome: &'a str,
        sessionless: bool,
    },
    Done,
    Applied {
        tool: &'a str,
        args: &'a Value,
        result: &'a Value,
    },
}

#[derive(Debug)]
pub struct Step {
    pub record: Value,
    pub result: Value,
    pub reminder: String,
}

fn fits(beat: &str, f: &Facts) -> bool {
    match beat {
        "plugins" => !f.plugins.is_empty(),
        "tour" => f.tours,
        _ => true,
    }
}
pub fn new_record(f: &Facts, now: f64, run_id: &str) -> Value {
    let beats: Map<_, _> = BEATS
        .into_iter()
        .map(|b| {
            (
                b.to_owned(),
                json!(if fits(b, f) { "pending" } else { "skipped" }),
            )
        })
        .collect();
    json!({"run_id":run_id,"phase":"onboarding","beats":beats,"waiting":null,
        "picks":{"name":null,"accent":null,"mode":null,"layout":null,"connected":[],"newly_connected":[],"installed":[],"tour":null,"build":null,"build_options":[]},
        "look_around":"not_offered","facts":f.stored(),"ended_by":null,"started_at":now,"updated_at":now})
}
pub fn next_beat(r: &Value) -> Option<&'static str> {
    BEATS
        .into_iter()
        .find(|b| matches!(r["beats"][*b].as_str(), Some("pending" | "shown")))
}
fn next(r: &Value) -> &'static str {
    next_beat(r).unwrap_or("done")
}
pub fn is_active(r: &Value) -> bool {
    r["phase"] == "onboarding"
}
pub fn applies_to(tool: &str) -> bool {
    matches!(tool, "set_theme" | "manage_connections" | "gui_tour")
}

pub fn card(beat: &str, f: &Facts, picks: &Value) -> Option<Value> {
    Some(match beat {
        "name" | "connectors" => json!({}),
        "theme" => json!({"picker":"accent"}),
        "layout" => {
            json!({"options":[{"id":"sidebar-left","label":"Basic"},{"id":"terminal-deck","label":"Elite"}]})
        }
        "plugins" => json!({"plugins":f.plugins.iter().take(MAX_PLUGINS).collect::<Vec<_>>()}),
        "tour" => {
            json!({"options":[{"id":"quick","label":"Quick tour"},{"id":"full","label":"Show me everything"},{"id":"skip","label":"Skip, let's build something"}]})
        }
        "build" => json!({"options":card_options(&picks["build_options"])}),
        _ => return None,
    })
}
fn keys(beat: &str) -> &'static [&'static str] {
    match beat {
        "name" => &["name"],
        "theme" => &["accent", "mode"],
        "layout" => &["layout"],
        "connectors" => &["connected", "newly_connected"],
        "plugins" => &["installed"],
        "tour" => &["tour"],
        "build" => &["build"],
        _ => &[],
    }
}
fn accepted<'a>(beat: &str, picks: &'a Value) -> Option<Vec<&'a str>> {
    match beat {
        "layout" => Some(vec!["sidebar-left", "terminal-deck"]),
        "tour" => Some(vec!["quick", "full", "skip"]),
        "build" => Some(
            picks["build_options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v["id"].as_str())
                .chain([FIXED_ID, OWN_ID])
                .collect(),
        ),
        _ => None,
    }
}
pub fn valid_answer(beat: &str, answer: &Value, f: &Facts, picks: &Value) -> bool {
    let Some(fields) = answer.as_object() else {
        return false;
    };
    if fields.get("label").is_some_and(|v| !v.is_string())
        || !fields.keys().any(|k| k != "label")
        || fields
            .keys()
            .any(|k| k != "label" && !keys(beat).contains(&k.as_str()))
    {
        return false;
    }
    if let Some(options) = accepted(beat, picks) {
        return answer[beat].as_str().is_some_and(|s| options.contains(&s));
    }
    let names = |v: &Value| v.as_array().is_some_and(|a| a.iter().all(Value::is_string));
    match beat {
        "name" => answer[beat].as_str().is_some_and(|s| !s.trim().is_empty()),
        "theme" => fields.values().all(|v| v.is_null() || v.is_string()),
        "plugins" => answer["installed"].as_array().is_some_and(|a| {
            a.iter()
                .all(|v| v.as_str().is_some_and(|s| f.plugins.iter().any(|p| p == s)))
        }),
        "connectors" => {
            names(&answer["connected"]) && fields.get("newly_connected").is_none_or(names)
        }
        _ => false,
    }
}

fn after(beat: &str, r: &Value) -> String {
    if matches!(beat, "tour" | "build") {
        if let Some(v) = r["picks"][beat].as_str().filter(|s| !s.is_empty()) {
            return format!("{beat}_{v}");
        }
    }
    format!("after_{beat}")
}
fn present(r: &mut Value, b: &str, p: &Value, result: &mut Value) {
    for &k in keys(b) {
        if let Some(v) = p.get(k) {
            r["picks"][k] = v.clone();
            result[k] = v.clone();
        }
    }
}
fn settle(r: &mut Value, b: &str, patch: &Value) {
    r["beats"][b] = "done".into();
    present(r, b, patch, &mut json!({}));
}

fn applied(r: &mut Value, tool: &str, args: &Value, result: &Value) -> String {
    let mut settled = None;
    let mut repeated = None;
    let mut finish = |b: &'static str, patch: &Value| {
        if r["beats"][b] != "done" {
            settled = Some(b)
        } else if matches!(b, "theme" | "layout") {
            repeated = Some(b)
        }
        settle(r, b, patch);
        if r["waiting"]["beat"] == b {
            r["waiting"] = Value::Null;
        }
    };
    match tool {
        "set_theme" => {
            let v = if result["applied"].as_object().is_some_and(|o| !o.is_empty()) {
                &result["applied"]
            } else {
                &result["picked"]
            };
            if v.get("accent").is_some() || v.get("mode").is_some() {
                finish("theme", v)
            }
            if v["layout"].as_str().is_some_and(|s| !s.is_empty()) {
                finish("layout", v)
            }
        }
        "manage_connections"
            if args["action"] == "display" && result.get("connected").is_some() =>
        {
            let names = |k: &str| result[k].as_array().cloned().unwrap_or_default();
            finish(
                "connectors",
                &json!({"connected":names("connected"),"newly_connected":names("newly_connected")}),
            )
        }
        "gui_tour" if args["action"] == "start" && !truthy(&result["error"]) => finish(
            "tour",
            &json!({"tour":args["preset"].as_str().filter(|s|!s.is_empty()).unwrap_or("full")}),
        ),
        _ => {}
    }
    settled
        .map(|b| format!("after_{b}"))
        .or_else(|| repeated.map(|b| format!("already_{b}")))
        .unwrap_or_default()
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn transition(r: &mut Value, event: Event<'_>, f: &Facts, now: f64) -> (Value, String) {
    use Event::*;
    let empty = String::new();
    if !is_active(r) {
        return match event {
            Applied { .. } => (json!({}), empty),
            Done if r["phase"] == "complete" => (json!({"completed":true}), "complete".into()),
            End { sessionless, .. } => {
                if sessionless && r.is_object() {
                    r["sessionless"] = true.into();
                }
                (json!({"skipped_all":true}), empty)
            }
            _ => (
                json!({"error":"Onboarding is over in this chat; it is a normal chat now."}),
                empty,
            ),
        };
    }
    if !r["beats"].is_object() || !r["picks"].is_object() {
        return (json!({"error":"invalid setup record"}), empty);
    }
    match &event {
        Shown { beat, .. }
        | Answered { beat, .. }
        | TimedOut { beat, .. }
        | Wrote { beat, .. }
        | Skipped { beat, .. }
        | Recorded { beat, .. }
            if !BEATS.contains(beat) =>
        {
            return (json!({"error":"unknown beat"}), empty)
        }
        _ => {}
    }
    match event {
        Shown {
            beat,
            tool_call_id,
            options,
            suggest,
        } => {
            if !fits(beat, f) {
                r["beats"][beat] = "skipped".into();
                return (
                    json!({"beat":beat,"skipped":true,"next":next(r)}),
                    "moved_on".into(),
                );
            }
            if beat == "build" && (truthy(options) || !truthy(&r["picks"]["build_options"])) {
                if let Some(error) = pick_error(options, f, &r["picks"]) {
                    return (json!({"error":error}), empty);
                }
                r["picks"]["build_options"] = Value::Array(
                    options
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|o| json!({"id":o["id"],"label":o["label"].as_str().unwrap().trim()}))
                        .collect(),
                );
            }
            if beat == "connectors" && r["look_around"] == "not_offered" {
                r["look_around"] = "offered".into();
                if !suggest.as_array().is_some_and(|a| {
                    a.iter()
                        .any(|s| s.as_str().is_some_and(|s| !s.trim().is_empty()))
                }) {
                    return (json!({"error":"offer first"}), "offer_first".into());
                }
            }
            for b in BEATS.into_iter().take_while(|b| *b != beat) {
                if r["beats"][b] == "shown" {
                    r["beats"][b] = "done".into();
                }
            }
            if r["beats"][beat] != "done" {
                r["beats"][beat] = "shown".into();
            }
            r["waiting"] = json!({"beat":beat,"tool_call_id":tool_call_id,"since":now});
            (json!({}), empty)
        }
        Answered { beat, answer, said } => {
            r["waiting"] = Value::Null;
            if !valid_answer(beat, answer, f, &r["picks"]) {
                return (
                    json!({"beat":beat,"error":format!("Invalid answer for {beat}. Show this card again.")}),
                    empty,
                );
            }
            settle(r, beat, answer);
            let mut result = json!({"beat":beat,"answer":answer,"next":next(r)});
            if !said.is_empty() {
                result["said"] = said.into();
            }
            (result, after(beat, r))
        }
        Wrote { beat, present: p } | TimedOut { beat, present: p } => {
            r["waiting"] = Value::Null;
            let (key, reminder) = if matches!(event, Wrote { .. }) {
                ("wrote_instead", "wrote")
            } else {
                ("timed_out", "timed_out")
            };
            let mut result = json!({"beat":beat,(key):true});
            present(r, beat, p, &mut result);
            (result, reminder.into())
        }
        Recorded {
            beat,
            value,
            present: p,
        } => {
            if matches!(beat, "theme" | "layout") {
                return (
                    json!({"error":format!("Apply the {beat} with set_theme; its result settles this beat."),"next":next(r)}),
                    empty,
                );
            }
            if let Some(options) = accepted(beat, &r["picks"]) {
                if !options.contains(&value) {
                    return (
                        json!({"error":format!("value for {beat} must be one of: {}.",options.join(", ")),"next":next(r)}),
                        empty,
                    );
                }
            }
            settle(r, beat, &json!({(beat):value}));
            let mut result = json!({"recorded":beat,"next":next(r)});
            present(r, beat, p, &mut result);
            (result, after(beat, r))
        }
        Skipped { beat, present: p } => {
            r["beats"][beat] = "skipped".into();
            let mut result = json!({"recorded":beat,"skipped":true,"next":next(r)});
            present(r, beat, p, &mut result);
            (result, "moved_on".into())
        }
        End {
            outcome,
            sessionless,
        } => {
            r["phase"] = "skipped".into();
            r["ended_by"] = outcome.into();
            r["waiting"] = Value::Null;
            if sessionless {
                r["sessionless"] = true.into();
            }
            for b in BEATS {
                if r["beats"][b] != "done" {
                    r["beats"][b] = "skipped".into();
                }
            }
            (json!({"skipped_all":true}), "skip_all".into())
        }
        Done => {
            if r["beats"]["build"] == "pending" {
                return (
                    json!({"error":"Show the first build card before completing setup.","next":next(r)}),
                    empty,
                );
            }
            r["beats"]["build"] = "done".into();
            (json!({}), "complete".into())
        }
        Applied { tool, args, result } => (json!({}), applied(r, tool, args, result)),
    }
}

pub fn apply(record: &Value, event: Event<'_>, facts: &Facts, now: f64) -> Step {
    let mut updated = record.clone();
    let (mut result, reminder) = transition(&mut updated, event, facts, now);
    if is_active(&updated) && updated["beats"]["build"] == "done" {
        updated["phase"] = "complete".into();
        updated["ended_by"] = "done".into();
        updated["waiting"] = Value::Null;
        result["completed"] = true.into();
    }
    if is_active(record) && updated != *record {
        updated["updated_at"] = now.into();
    }
    Step {
        record: updated,
        result,
        reminder,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Facts {
        os,
        arch => "",
        machine_kind => "computer",
        nvidia_platform => null,
        facts_source => "local",
        locale => null,
        plugins => [],
        tours => true,
        full_name => null,
    }
}

/// Owned input records for hosts retaining events beyond a single step.
pub mod owned {
    crate::native::records::snapshot! {
        dataclass(frozen = true, keyword_only = false)
        pub struct Shown {
            beat: String,
            tool_call_id: String => "",
            options: serde_json::Value => null,
            suggest: serde_json::Value => null,
        }
    }

    crate::native::records::snapshot! {
        dataclass(frozen = true, keyword_only = false)
        pub struct Answered {
            beat: String,
            answer: std::collections::BTreeMap<String, serde_json::Value>,
            said: String => "",
        }
    }

    crate::native::records::snapshot! {
        dataclass(frozen = true, keyword_only = false)
        pub struct Wrote {
            beat: String,
            present: serde_json::Value => null,
        }
    }

    crate::native::records::snapshot! {
        dataclass(frozen = true, keyword_only = false)
        pub struct TimedOut {
            beat: String,
            present: serde_json::Value => null,
        }
    }

    crate::native::records::snapshot! {
        dataclass(frozen = true, keyword_only = false)
        pub struct Recorded {
            beat: String,
            value: String,
            present: serde_json::Value => null,
        }
    }

    crate::native::records::snapshot! {
        dataclass(frozen = true, keyword_only = false)
        pub struct Skipped {
            beat: String,
            present: serde_json::Value => null,
        }
    }

    crate::native::records::snapshot! {
        dataclass(frozen = true, keyword_only = false)
        pub struct End {
            outcome: String => "skipped",
            sessionless: bool => false,
        }
    }

    crate::native::records::snapshot! {
        dataclass(frozen = true, keyword_only = false)
        pub struct Applied {
            tool: String,
            args: std::collections::BTreeMap<String, serde_json::Value>,
            result: std::collections::BTreeMap<String, serde_json::Value>,
        }
    }
}
crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    Step {
        record,
        result,
        reminder => "",
    }
}

crate::native::inputs::fields! {
    Args {
        action,
        preset || "full",
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        phase,
    }
    Result {
        applied,
        connected,
        error,
        newly_connected,
        picked || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Answer {
        installed,
        label => "",
        name,
    }
    Values {
        layout,
    }
}

crate::native::inputs::required! {
    Answer {
        installed,
        name,
    }
    Option {
        id,
    }
    Record {
        beats,
        look_around,
        picks,
        waiting,
    }
    Values {
        layout,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Answer {
        connected ["connected"],
    }
    Result {
        connected ["connected"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Result {
        applied_or_picked ["applied", "picked"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Known {
        plugins,
    }
    Picks {
        build_options,
    }
}

crate::native::inputs::edits! {
    Data {
        pop_full_name remove ["full_name"],
    }
}

crate::native::inputs::assign! {
    Data {
        set_plugins ["plugins"],
    }
    Record {
        set_look_around ["look_around"] => "offered",
        set_sessionless ["sessionless"] => true,
        set_waiting ["waiting"],
    }
}

crate::native::inputs::checks! {
    Args {
        action_is_display ["action"] eq => "display",
        action_is_start ["action"] eq => "start",
    }
}

#[cfg(test)]
mod tests {
    use super::{Event::*, *};
    fn show<'a>(beat: &'a str, options: &'a Value) -> Event<'a> {
        Shown {
            beat,
            tool_call_id: "id",
            options,
            suggest: &Value::Null,
        }
    }
    #[test]
    fn stored_facts_and_initial_selection() {
        let mut f = Facts::new("linux");
        f.full_name = Some("private name".into());
        f.tours = false;
        let r = new_record(&f, 1.0, "run");
        assert!(!r.to_string().contains("private name"));
        assert_eq!(
            Facts::from_stored(&r["facts"]).unwrap().stored(),
            f.stored()
        );
        assert_eq!(r["beats"]["plugins"], "skipped");
        assert_eq!(r["beats"]["tour"], "skipped");
        assert_eq!(next_beat(&r), Some("name"));
        assert_eq!(apply(&r, Done, &f, 5.0).record, r);
        assert!(apply(&r, show("unknown", &Value::Null), &f, 1.).result["error"].is_string());
    }
    #[test]
    fn offer_once_timeout_and_present_filter() {
        let f = Facts::new("linux");
        let r = new_record(&f, 0., "");
        let offered = apply(&r, show("connectors", &Value::Null), &f, 1.);
        assert_eq!(offered.reminder, "offer_first");
        assert_eq!(r["look_around"], "not_offered");
        let open = apply(&offered.record, show("connectors", &Value::Null), &f, 2.);
        assert_eq!(open.record["waiting"]["since"], 2.);
        let stopped = apply(
            &open.record,
            TimedOut {
                beat: "connectors",
                present: &json!({"connected":["mail"],"name":"ignore"}),
            },
            &f,
            3.,
        );
        assert_eq!(
            stopped.result,
            json!({"beat":"connectors","timed_out":true,"connected":["mail"]})
        );
        assert!(stopped.record["waiting"].is_null());
        let wrote = apply(
            &open.record,
            Wrote {
                beat: "connectors",
                present: &Value::Null,
            },
            &f,
            4.,
        );
        assert_eq!(wrote.result["wrote_instead"], true);
    }
    #[test]
    fn answer_validation_and_pick_whitelist() {
        let mut f = Facts::new("linux");
        f.plugins = (0..7).map(|i| i.to_string()).collect();
        let r = new_record(&f, 0., "");
        assert_eq!(
            card("plugins", &f, &r["picks"]).unwrap()["plugins"]
                .as_array()
                .unwrap()
                .len(),
            5
        );
        assert!(!valid_answer("name", &json!({"name":" "}), &f, &r["picks"]));
        assert!(!valid_answer(
            "plugins",
            &json!({"installed":["other"]}),
            &f,
            &r["picks"]
        ));
        assert!(!valid_answer(
            "connectors",
            &json!({"connected":[1]}),
            &f,
            &r["picks"]
        ));
        let a = apply(
            &r,
            Answered {
                beat: "name",
                answer: &json!({"name":"Ada","label":"display"}),
                said: "Ada",
            },
            &f,
            1.,
        );
        assert_eq!(a.result["said"], "Ada");
        assert_eq!(a.result["next"], "theme");
        assert!(a.record["picks"].get("label").is_none());
        assert!(apply(
            &r,
            Recorded {
                beat: "theme",
                value: "red",
                present: &Value::Null
            },
            &f,
            1.
        )
        .result["error"]
            .is_string());
    }
    #[test]
    fn applied_tools_and_repeated_updates() {
        let f = Facts::new("linux");
        let r = apply(
            &new_record(&f, 0., ""),
            show("layout", &Value::Null),
            &f,
            1.,
        )
        .record;
        let result = json!({"applied":{"layout":"terminal-deck","accent":"red","name":"ignored"}});
        let update = || Applied {
            tool: "set_theme",
            args: &Value::Null,
            result: &result,
        };
        let a = apply(&r, update(), &f, 2.);
        assert_eq!(a.reminder, "after_layout");
        assert!(a.record["waiting"].is_null());
        assert_eq!(a.record["picks"]["accent"], "red");
        assert!(a.record["picks"]["name"].is_null());
        let b = apply(&a.record, update(), &f, 3.);
        assert_eq!(b.reminder, "already_layout");
        assert_eq!(b.record["updated_at"], 2.);
        let c = apply(
            &b.record,
            Applied {
                tool: "gui_tour",
                args: &json!({"action":"start"}),
                result: &json!({}),
            },
            &f,
            4.,
        );
        assert_eq!(c.record["picks"]["tour"], "full");
        let d = apply(
            &c.record,
            Applied {
                tool: "manage_connections",
                args: &json!({"action":"display"}),
                result: &json!({"connected":["mail"]}),
            },
            &f,
            5.,
        );
        assert_eq!(d.record["picks"]["connected"], json!(["mail"]));
    }
    #[test]
    fn build_selection_survives_redisplay_and_completes_once() {
        let f = Facts::new("linux");
        let r = new_record(&f, 0., "");
        assert!(apply(&r, show("build", &Value::Null), &f, 1.).result["error"].is_string());
        let a = apply(
            &r,
            show(
                "build",
                &json!([{"id":"notes","label":"  Wiki ","secret":1}]),
            ),
            &f,
            2.,
        );
        let b = apply(&a.record, show("build", &Value::Null), &f, 3.);
        assert_eq!(
            b.record["picks"]["build_options"],
            json!([{"id":"notes","label":"Wiki"}])
        );
        assert_eq!(
            card("build", &f, &b.record["picks"]).unwrap()["options"][1]["id"],
            FIXED_ID
        );
        let bad = apply(
            &b.record,
            Answered {
                beat: "build",
                answer: &json!({"build":"week"}),
                said: "",
            },
            &f,
            4.,
        );
        assert!(bad.result["error"].is_string());
        assert!(is_active(&bad.record));
        let c = apply(
            &b.record,
            Answered {
                beat: "build",
                answer: &json!({"build":"notes"}),
                said: "",
            },
            &f,
            5.,
        );
        assert_eq!(c.result["completed"], true);
        assert_eq!(c.reminder, "build_notes");
        assert_eq!(apply(&c.record, Done, &f, 6.).record, c.record);
        assert_eq!(
            apply(
                &r,
                Recorded {
                    beat: "build",
                    value: OWN_ID,
                    present: &Value::Null
                },
                &f,
                3.
            )
            .result["completed"],
            true
        );
    }
    #[test]
    fn retire_and_repeat_end() {
        let f = Facts::new("linux");
        let s = apply(
            &new_record(&f, 1., ""),
            Skipped {
                beat: "name",
                present: &Value::Null,
            },
            &f,
            2.,
        );
        assert_eq!(s.result["next"], "theme");
        let ended = apply(
            &s.record,
            End {
                outcome: "replaced",
                sessionless: false,
            },
            &f,
            3.,
        );
        assert_eq!(next_beat(&ended.record), None);
        let retired = apply(
            &ended.record,
            End {
                outcome: "deleted",
                sessionless: true,
            },
            &f,
            4.,
        );
        assert_eq!(retired.record["sessionless"], true);
        assert_eq!(retired.record["ended_by"], "replaced");
        assert_eq!(retired.record["updated_at"], 3.);
        assert!(apply(&retired.record, Done, &f, 5.).result["error"].is_string());
    }
}
