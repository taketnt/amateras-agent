use amateras_agent::{
    agent::*,
    hermes_cli::{config_language::resolve_display_language, moa_config::*},
};
use i18n_layers::{Catalog, Source};
use serde_json::json;
#[test]
fn language_registration_order_and_fallback() {
    let mut c = Catalog::default();
    c.load_yaml("en", "core", Source::Bundled, "fallback: Hello {name}\n")
        .unwrap();
    c.load_yaml("ja", "core", Source::Bundled, "base: yes-text\n")
        .unwrap();
    let pack = |s: &str| Source::Pack {
        source: s.into(),
        endonym: None,
        rtl: false,
    };
    let a = c
        .register("ja", "core", pack("a"), &json!({"title":"one"}))
        .unwrap();
    let b = c
        .register("ja", "core", pack("b"), &json!({"title":"two"}))
        .unwrap();
    c.register("ja", "core", Source::Overlay, &json!({"title":"zero"}))
        .unwrap();
    assert_eq!(
        resolve_display_language(" JA_jp ", &mut c).as_deref(),
        Some("ja")
    );
    assert_eq!(c.t("jp", "title", &Default::default()), "two");
    assert!(c.unregister_pack(b));
    assert_eq!(c.t("ja", "title", &Default::default()), "one");
    assert!(c.unregister_pack(a));
    assert_eq!(c.t("ja", "title", &Default::default()), "zero");
    assert_eq!(
        c.t("ja", "fallback", &[("name".into(), "世界".into())].into()),
        "Hello 世界"
    );
    assert_eq!(
        c.t("ja", "fallback", &[("other".into(), "x".into())].into()),
        "Hello {name}"
    );
    assert!(!c.surface_catalog("ja", "core").contains_key("base"));
    assert_eq!(c.language_options()[1]["endonym"], "日本語");
    assert!(c
        .register(
            "ja",
            "core",
            Source::Overlay,
            &json!({"a.b":"1","a":{"b":"2"}})
        )
        .is_err());
    assert_eq!(c.t("ja", "title", &Default::default()), "zero");
}
#[test]
fn language_surface_and_review() {
    let mut c = Catalog::default();
    c.register("zh-hant", "tui", Source::Bundled, &json!({"title":"繁體"}))
        .unwrap();
    assert_eq!(c.surface_catalog("zh-TW", "tui")["title"], "繁體");
    assert!(c
        .register("../en", "core", Source::Overlay, &json!({}))
        .is_err());
    c.register(
        "ja",
        "core",
        Source::Overlay,
        &json!({"display.review.label.skill":"スキル"}),
    )
    .unwrap();
    let r = background_review::classify_review_result(
        &c,
        "ja",
        &["📝 スキル追加".into(), "Skipped: no memory".into()],
    );
    assert!(r.skills && !r.memory);
}
#[test]
fn language_progress() {
    use local_prompt_progress::*;
    let p = json!({"total":8,"processed":1,"time_ms":250});
    assert_eq!(prompt_progress_percent(&p), Some(12));
    assert!(prompt_progress(
        &json!({"prompt_progress":p,"choices":[{"delta":{"reasoning":"real"}}]})
    )
    .is_none());
    assert_eq!(
        with_prompt_progress(json!({"extra_body":{"return_progress":false}}))["extra_body"]
            ["return_progress"],
        false
    );
    let mut clock = PromptReadingClock::new(0.);
    assert_eq!(clock.tick(&p, 5.), Some(0.25));
    assert_eq!(clock.tick(&p, 8.), None);
    assert_eq!(
        clock.tick(&json!({"processed":3,"time_ms":4000}), 9.),
        Some(1.)
    );
}
#[test]
fn language_review_idle() {
    use review_signals::*;
    let mut q = review_idle_queue::Queue::default();
    let mut c = Counters {
        user_turns: 3,
        tool_iterations: 7,
        memory_interval: 2,
        skill_interval: 5,
    };
    let due = c.due(&["memory".into(), "skill_manage".into()].into(), true);
    assert!(due.memory && due.skills);
    q.note_turn_started();
    q.note_turn_started();
    q.enqueue("one", 5, 100, due);
    q.note_turn_finished(10);
    assert!(q.pop(30, true).is_none());
    q.note_turn_finished(31);
    assert!(q.pop(45, true).is_none());
    let (_, done) = q.pop(46, true).unwrap();
    c.acknowledge(done);
    assert_eq!(c.user_turns, 0);
    q.enqueue("two", 40, 10, due);
    q.enqueue("two", 45, 10, due);
    assert!(q.pop(50, false).is_some());
    let mut last = None;
    assert!(!idle_schedule::interval_due(&mut last, 0, 1));
    assert!(idle_schedule::interval_due(&mut last, 3600, 1));
}

#[test]
fn turn_advisor_privacy_and_accounting() {
    use moa_loop::*;
    let policy = redact::Policy::new(
        &json!({}),
        &redact_vault_values::Vault::default(),
        &json!({}),
    )
    .unwrap();
    let u = json!({"total_tokens":2,"cost_usd":0.5,"input_messages":["private"]});
    let refs = [
        Reference {
            label: "a",
            text: "a@b.example",
            usage: &u,
        },
        Reference {
            label: "b",
            text: " [failed: busy]",
            usage: &u,
        },
    ];
    let mut g = guidance_inputs(&refs, coerce_privacy_filter(&json!(true)), false, &policy);
    assert!(!g.prompt.contains("a@b.example"));
    assert!(g.prompt.contains("unavailable: b"));
    assert!(!g.metrics[0].to_string().contains("private"));
    assert_eq!(g.spend.total_tokens, 4);
    assert_eq!(g.spend.consume().cost_usd, Some(1.));
    assert!(!g.spend.has_token_usage());
    let d = guidance_inputs(&refs, Privacy::Display, true, &policy);
    assert!(d.prompt.contains("a@b.example"));
    assert!(!d.metrics[0].to_string().contains("a@b.example"));
    let merged = moa_alternation::merge_same_role_messages(&[
        json!({"role":"user","content":"a"}),
        json!({"role":"user","content":"b"}),
    ]);
    assert_eq!(merged[0]["content"], "a\n\nb");
}
#[test]
fn turn_question_once() {
    use side_question_request::*;
    let mut grants = side_question_lease::Grants::default();
    let history = [
        json!({"role":"system","content":"private"}),
        json!({"role":"assistant","content":"done"}),
        json!({"role":"user","content":"pending"}),
    ];
    let c = Capture {
        home: "a",
        turn: "t",
        history: &history,
    };
    for token in ["q", "bad", "stale"] {
        assert!(grants.issue(token, "a", "t", 5, true))
    }
    assert!(!grants.issue("unattended", "a", "t", 5, false));
    assert!(c
        .text_only(
            &mut grants,
            "bad",
            "hi",
            10,
            &json!({"extra_body":{"tools":[{"type":"web_search"}]}})
        )
        .is_err());
    assert!(c
        .text_only(&mut grants, "stale", "hi", 66, &json!({}))
        .is_err());
    let req = c
        .text_only(
            &mut grants,
            "q",
            "hi",
            10,
            &json!({"tools":[{"type":"function"}]}),
        )
        .unwrap();
    assert_eq!(req["messages"][2]["content"], "hi");
    assert!(req.get("tools").is_none());
    assert!(c.text_only(&mut grants, "q", "hi", 10, &json!({})).is_err());
    assert!(!side_question::render_history_for_side_question(&history, 100).contains("private"));
}
#[test]
fn turn_recovery_and_handoff() {
    use kanban_turn_recovery::*;
    let mut r = json!({"failed":true,"failure_retryable":true});
    assert!(should_recover_turn(&r, 1, 3, true));
    assert!(!should_recover_turn(&r, 3, 3, true));
    assert!(!should_recover_turn(&r, 0, 3, false));
    r["failure_reason"] = "billing".into();
    assert!(!should_recover_turn(&r, 0, 3, true));
    assert_eq!(recovery_delay_seconds(20), 90);
    let msgs = [json!({"role":"tool","name":"kanban_schedule"})];
    assert!(kanban_stop::build_kanban_stop_nudge(Some("task"), "", &msgs, 0, 2).is_none());
    assert!(kanban_stop::build_kanban_stop_nudge(Some("task"), "", &[], 0, 2).is_some());
}
#[test]
fn turn_suggestion_and_oneshot() {
    let mut b = prompt_suggestion::Backoff::default();
    for _ in 0..20 {
        b.publish("next");
        b.score("nextdoor")
    }
    for _ in 0..9 {
        assert!(!b.eligible("cli", true, false))
    }
    assert!(b.eligible("cli", true, false));
    b.publish("next");
    b.score("NEXT please");
    assert!(b.eligible("cli", true, false));
    let defs = [
        json!({"function":{"name":"delegate_task","parameters":{"properties":{"action":{},"tasks":{"items":{"required":["goal","group"],"properties":{"goal":{},"group":{}}}}}}}}),
    ];
    let out = oneshot_footprint::oneshot_tool_schemas(&defs);
    assert!(out[0]
        .pointer("/function/parameters/properties/action")
        .is_none());
    assert_eq!(
        out[0].pointer("/function/parameters/properties/tasks/items/required"),
        Some(&json!(["goal"]))
    );
    assert!(defs[0]
        .pointer("/function/parameters/properties/action")
        .is_some());
}
