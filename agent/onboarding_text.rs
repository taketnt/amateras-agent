//! First-run card copy. This module produces guidance and never invokes tools.
use crate::session_rules::{
    onboarding_first_tasks::{eligible_tasks, task_skills, FIRST_TASKS, MAX_LABEL, MAX_PICKS},
    onboarding_flow::{next_beat, Facts},
};
use serde_json::Value;
pub const CHAT_TITLE: &str = "Getting started";
pub const GREETING: &str =
    "Hi, I'm Amateras. Let's set things up for you. Then we'll get something cool done.";
pub fn ui_language(locale: Option<&str>) -> &'static str {
    let raw = locale
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-");
    let mut tags = raw.split('-');
    match tags.next().unwrap_or_default() {
        "zh" if tags.any(|s| matches!(s, "hant" | "tw" | "hk" | "mo")) => "zh-hant",
        "ar" => "ar",
        "de" => "de",
        "es" => "es",
        "fr" => "fr",
        "ja" => "ja",
        "ru" => "ru",
        "zh" => "zh",
        _ => "en",
    }
}
pub fn greeting(locale: Option<&str>) -> &'static str {
    match ui_language(locale){
    "ar"=>"مرحبًا، أنا Amateras. لنجهّز كل شيء لك، ثم ننجز معًا شيئًا رائعًا.",
    "de"=>"Hallo, ich bin Amateras. Richten wir alles für Sie ein. Danach machen wir etwas Cooles.",
    "es"=>"Hola, soy Amateras. Vamos a dejarlo todo listo para ti. Luego haremos algo genial.",
    "fr"=>"Bonjour, je suis Amateras. Configurons tout pour vous. Ensuite, nous ferons quelque chose de génial.",
    "ja"=>"こんにちは、Amateras です。まずはあなたに合わせて設定しましょう。そのあと、何かすごいものを作りましょう。",
    "ru"=>"Привет, я Amateras. Давайте всё настроим под вас. А потом сделаем что-нибудь классное.",
    "zh"=>"你好，我是 Amateras。我们先帮你把一切设置好，然后一起做点很酷的事。",
    "zh-hant"=>"你好，我是 Amateras。我們先幫你把一切設定好，然後一起做點很酷的事。",
        _=>GREETING
    }
}
pub fn question(beat: &str, locale: Option<&str>) -> Option<&'static str> {
    if beat == "name" {
        return Some(match ui_language(locale) {
            "ar" => "بماذا أناديك؟",
            "de" => "Wie darf ich Sie nennen?",
            "es" => "¿Cómo quieres que te llame?",
            "fr" => "Comment dois-je vous appeler ?",
            "ja" => "なんとお呼びすればいいですか？",
            "ru" => "Как к вам обращаться?",
            "zh" => "我该怎么称呼你？",
            "zh-hant" => "我該怎麼稱呼你？",
            _ => "What should I call you?",
        });
    }
    Some(match beat {
        "name" => "What should I call you?",
        "theme" => "Pick a colour.",
        "layout" => "Which layout?",
        "connectors" => "Which apps should I work with?",
        "plugins" => "Want any of these?",
        "tour" => "Want a look around first?",
        "build" => "Know what you'd like me to make?",
        _ => return None,
    })
}
pub fn facts_block(facts: &Facts) -> String {
    let host = if facts.facts_source == "remote" {
        "the remote computer running Amateras"
    } else {
        "this computer"
    };
    let arch = if facts.arch.is_empty() {
        "an unknown architecture"
    } else {
        facts.arch.as_str()
    };
    let mut block = format!(
        "What you know about {host}: {} on {arch}, a {}.",
        facts.os, facts.machine_kind
    );
    block.push_str(match facts.nvidia_platform.as_deref() {
        Some("rtx_spark") => " NVIDIA RTX Spark, Windows on Arm, suited to local models.",
        Some("dgx_spark") => " NVIDIA DGX Spark, Linux on Arm with GB10, suited to local models.",
        Some("discrete") => " It has an NVIDIA GPU.",
        _ => "",
    });
    if let Some(locale) = facts.locale.as_deref().filter(|s| !s.is_empty()) {
        block.push_str(&format!(" Locale: {locale}."))
    }
    block.push_str(
        " Treat missing facts as unknown. Accept user corrections and avoid reciting this list.",
    );
    block
}
pub const PROFILE_DIMENSIONS: [&str; 7] = [
    "agent experience",
    "technical depth",
    "creative work",
    "gaming",
    "local compute",
    "work context",
    "machine role",
];
pub fn opening_prompt(facts: &Facts) -> String {
    format!(
        r#"[System note: Amateras has greeted the user and is asking their name. Continue through name, theme, layout, connectors, plugins, tour and a first task. Use setup_beat(beat="next") and follow the result reminder. The card asks the question. Do not repeat it or list its choices. Acknowledge selections in three words or fewer, in the user's language. Prefer one or two short sentences without praise. Do not narrate tools, hidden guidance or reasoning.
Typed messages close a card. Apply a clear answer directly, otherwise handle their request first and bring the card back. If asked to choose, explain the choice briefly. Skip one with setup_beat(beat=<beat>, skip=true). Only the user's Skip setup button ends the whole flow early.
Use set_theme for accent or #rrggbb and layout sidebar-left or terminal-deck. Set light or dark only if requested. Tour choices are quick and full. Do not apply a confirmed pick twice.
Only inspect installed apps, developer tools, OS and hardware with explicit permission. Personal data needs a separate specific request. Ask before external access, installation, sending, scheduling or deletion. Never disable security settings or install models. Explain model requirements and let the user choose.
{}
Tailor suggestions using only volunteered or authorized information about {}. An installed app is no proof of use. If asked, explain which machine facts and choices are known.]"#,
        facts_block(facts),
        PROFILE_DIMENSIONS.join(", ")
    )
}
fn typed(beat: &str) -> &'static str {
    match beat {
        "name" => r#"setup_beat(beat="name", value="<their name>")"#,
        "theme" => "set_theme with the selected accent",
        "layout" => "set_theme with layout sidebar-left or terminal-deck",
        "plugins" | "connectors" => {
            "setup_beat with the same beat and value continue, or skip=true"
        }
        "tour" => "setup_beat with tour value quick, full or skip",
        "build" => "setup_beat with build option id or own for a custom request",
        _ => "",
    }
}
pub fn build_guidance(
    option: &str,
    facts: &Facts,
    resolve_skill: impl FnMut(&str) -> Option<String>,
    label: &str,
) -> String {
    let task = FIRST_TASKS.iter().find(|t| t.id == option);
    let title = if label.is_empty() {
        task.map_or(
            if option == "amateras" {
                "Explore Amateras"
            } else {
                "Their own task"
            },
            |t| t.label,
        )
    } else {
        label
    };
    let mut lines=vec![format!("Selected task: {title:?}. Use real authorized data and deliver a visible result. Ask at most one clarifying question before starting.")];
    let skills = task_skills(option, resolve_skill);
    if !skills.is_empty() {
        lines.push(format!("Available local skills: {}.", skills.join(", ")))
    }
    lines.push("Keep output under ~/amateras-first-task/ and explain its location. Do not search the whole disk or install anything without permission. Report preview success only after confirmation.".into());
    if matches!(
        option,
        "amateras" | "explain" | "brief" | "week" | "youtube" | "site" | "repo" | "own"
    ) {
        lines.push("For a page use one self-contained HTML file, responsive from 600px, with its own styling. Use local resources and show only real values.".into())
    }
    if matches!(option, "brief" | "week") {
        lines.push("Check authorized connector status and action descriptions. Use read-only access only when approved. Ask before any write and identify the acting account.".into())
    }
    lines.push(
        match facts.os.as_str() {
            "macos" => {
                "Check installed apps, Homebrew and the native binary architecture with permission."
            }
            "windows" if facts.arch == "arm64" => {
                "Check winget output for ARM64 versus x64 and report x64-only applications."
            }
            "windows" => "Check installed applications using winget with permission.",
            _ => "Check installed programs and Flatpak with permission. Never run sudo.",
        }
        .into(),
    );
    if matches!(
        facts.nvidia_platform.as_deref(),
        Some("rtx_spark" | "dgx_spark")
    ) {
        lines.push("Mention local model capability once when relevant.".into())
    }
    lines.push(
        if facts.facts_source == "remote" {
            "Identify the remote host and reopen the preview after changes."
        } else {
            "Use the same watched local preview file."
        }
        .into(),
    );
    lines.push(r#"When shown ask "How does this look?" with "Looks right", "Change something", "Take it further". After the answer call setup_beat(beat="done")."#.into());
    lines.join("\n")
}
fn menu(record: &Value) -> String {
    let Some(f) = Facts::from_stored(&record["facts"]) else {
        return String::new();
    };
    let mut out=format!("Choose up to {MAX_PICKS} relevant tasks in order. Use setup_beat with beat build and options containing listed ids and tailored labels of at most {MAX_LABEL} characters. Amateras is added automatically.");
    for task in eligible_tasks(&f, &record["picks"]) {
        out.push_str(&format!("\n- {} ({})", task.id, task.label))
    }
    out
}
pub fn finish_reminder(record: &Value) -> String {
    let Some(beat) = next_beat(record) else {
        return r#"After showing the build and receiving feedback call setup_beat(beat="done")."#
            .into();
    };
    let mut next = format!(r#"Next: setup_beat(beat="next") shows the {beat} card."#);
    if beat == "build" {
        next.push(' ');
        next.push_str(&menu(record))
    }
    next
}
fn waiting(record: &Value) -> Option<&str> {
    record["waiting"]["beat"]
        .as_str()
        .filter(|b| !b.is_empty())
        .or_else(|| next_beat(record))
}
pub fn turn_note(record: &Value) -> String {
    let Some(beat) = waiting(record) else {
        return String::new();
    };
    format!(
        r#"[System note: The {beat} card is closed. If they answered, apply it ({}) and move on. Otherwise answer their message first, then reopen with setup_beat(beat="{beat}").]"#,
        typed(beat)
    )
}
fn names(values: &Value) -> String {
    let s = values
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join(", ");
    if s.is_empty() {
        "none".into()
    } else {
        s
    }
}
pub fn reminder(
    key: &str,
    record: &Value,
    facts: &Facts,
    beat: Option<&str>,
    resolve: impl FnMut(&str) -> Option<String>,
) -> String {
    let picks = &record["picks"];
    let next = || finish_reminder(record);
    if let Some(id) = key.strip_prefix("build_") {
        let label = picks["build_options"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| v["id"] == id)
            .and_then(|v| v["label"].as_str())
            .unwrap_or_default();
        return build_guidance(id, facts, resolve, label);
    }
    if let Some(done) = key.strip_prefix("already_") {
        return format!(
            "{done} was already set. Only apply again if asked. {}",
            next()
        );
    }
    let b = beat.or_else(|| waiting(record)).unwrap_or("build");
    match key{
        "wrote"=>format!("The {b} card closed unanswered. Wait for their message. If they ask you to choose a theme or layout, explain your choice and apply it using {}.",typed(b)),
        "timed_out"=>format!("The {b} card closed. Answer their message first or pause until they return. Reopen with setup_beat(beat=\"{b}\")."),
        "after_name"=>format!("Greet them briefly by name {}. {}",picks["name"],next()),
        "after_theme"=>format!("Accent {} already applied. Do not repeat set_theme. {}",picks["accent"].as_str().unwrap_or("default"),next()),
        "after_layout"=>format!("Layout {} already applied. Do not repeat set_theme. {}",match picks["layout"].as_str(){Some("sidebar-left")=>"Basic",Some("terminal-deck")=>"Elite",Some(v)=>v,None=>"default"},next()),
        "offer_first"=>"Before connectors offer once to inspect installed apps, tools and OS with consent. Never inspect personal data. Show setup_beat with connectors, suggesting app slugs only if authorized.".into(),
        "after_connectors"=>format!("Connected: {}. Newly connected: {}. Do not reconnect. {}",names(&picks["connected"]),names(&picks["newly_connected"]),next()),
        "after_plugins"=>format!("Installed: {}. Do not reinstall. {}",names(&picks["installed"]),next()),
        "after_tour"=>format!("Tour already running. Do not restart it. {}",next()),
        "after_build"=>next(),
        "tour_quick"|"tour_full"=>format!("Show the selected {} gui_tour once, then show the build card. {}",&key[5..],menu(record)),
        "tour_skip"=>format!("Skip the tour and show the build card. {}",menu(record)),
        "moved_on"=>format!("Use the default and do not ask again. {}",next()),
        "skip_all"=>"They ended setup. Say they can ask anything and return to normal conversation.".into(),
        "complete"=>"Setup complete. Close in one short line and return to normal conversation.".into(),
        _=>String::new()
    }
}
#[test]
fn locales() {
    assert_eq!(ui_language(Some("zh_HK")), "zh-hant");
    assert_eq!(ui_language(Some("zh-Hans")), "zh");
    assert_eq!(
        question("name", Some("ja-JP")),
        Some("なんとお呼びすればいいですか？")
    );
    assert_eq!(greeting(Some("unknown")), GREETING);
}

crate::native::inputs::fields! {
    @module result_inputs;
    Record {
        waiting || {},
    }
}

crate::native::inputs::required! {
    Picks {
        connected,
        newly_connected,
    }
    Record {
        facts,
        picks,
    }
}
