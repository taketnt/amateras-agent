use amateras_agent::{
    agent::{
        backend_identity::{BackendIdentity, FailureScope},
        battery::BatteryStatus,
        chat_completion_helpers::NonStreamWatchdogs,
        coding_context::ContextProfile,
        compaction::row_kinds::RowKind,
    },
    gateway::config::{ChannelOverride, Platform, PlatformConfig},
    native::records::RecordError,
    persistence::authority::bindings::LocalLineage,
    tools::results::BudgetConfig,
};
use serde_json::{json, Value};
#[test]
fn conversation_defaults_and_isolation() {
    let mut first = ContextProfile::try_from(json!({"name":"coding"})).unwrap();
    first.compact_skill_categories.push("a".into());
    let other = ContextProfile::try_from(json!({"name":"coding","model_hint":null})).unwrap();
    assert!(other.compact_skill_categories.is_empty() && other.model_hint.is_none());
    assert_eq!(other.guidance, "");
    assert_eq!(BackendIdentity::try_from(json!({})).unwrap().model, "");
}
#[test]
fn conversation_shape() {
    for (doc, expected) in [
        (Value::Null, RecordError::NotObject),
        (json!({}), RecordError::Missing("name")),
        (json!({"name":null}), RecordError::Invalid("name")),
        (
            json!({"name":"x","unrecognized":"private"}),
            RecordError::UnexpectedField,
        ),
        (
            json!({"name":"x","compact_skill_categories":["a",7]}),
            RecordError::Invalid("compact_skill_categories"),
        ),
    ] {
        assert_eq!(ContextProfile::try_from(doc).err(), Some(expected))
    }
}
#[test]
fn conversation_labels() {
    for label in ["credential", "endpoint", "model"] {
        assert_eq!(
            FailureScope::from_wire_label(label).unwrap().wire_label(),
            label
        )
    }
    assert!(FailureScope::from_wire_label("missing").is_none());
    assert_eq!(
        RowKind::from_wire_label("tool_result")
            .unwrap()
            .wire_label(),
        "tool_result"
    );
}
#[test]
fn conversation_limits() {
    let w=NonStreamWatchdogs::try_from(json!({"codex":true,"stale_timeout":60,"est_tokens":42,"ttfb_enabled":true,"ttfb_timeout":3,"idle_enabled":false,"idle_timeout":0,"idle_requires_progress":true})).unwrap();
    assert_eq!(w.progress_timeout, 0.);
    assert_eq!(w.est_tokens, 42);
    assert!(BatteryStatus::try_from(json!({"available":true,"percent":256})).is_err());
    assert_eq!(
        BatteryStatus::try_from(json!({"available":false}))
            .unwrap()
            .plugged,
        None
    );
}
#[test]
fn host_channel_policy() {
    let row = json!({"model":"demo","allow_silence":false,"idle_compact_after_seconds":"-3","token":"hidden"});
    let ov = ChannelOverride::from_dict(&row);
    assert_eq!(
        ov.to_dict(),
        json!({"model":"demo","allow_silence":false,"idle_compact_after_seconds":0})
    );
    assert!(
        ChannelOverride::from_dict(&json!({"idle_compact_after_seconds":false}))
            .idle_compact_after_seconds
            .is_none()
    );
    let p = PlatformConfig::from_dict(&json!({"channel_overrides":{"a":row,"b":false}}));
    assert_eq!(p.channel_overrides, json!({"a":ov.to_dict()}));
}
#[test]
fn host_platform() {
    assert_eq!(
        Platform::from_wire_label("telegram")
            .unwrap()
            .token_env_name(),
        Some("TELEGRAM_BOT_TOKEN")
    );
    assert_eq!(Platform::Webhook.token_env_name(), None);
    assert_eq!(Platform::WhatsappCloud.wire_label(), "whatsapp_cloud");
}
#[test]
fn host_identity() {
    let lineage = LocalLineage::try_from(json!({"owner":"a","lineage":["a","b"]})).unwrap();
    assert_eq!(lineage.owner.0, "a");
    assert_eq!(lineage.lineage[1].0, "b");
    assert_eq!(
        LocalLineage::try_from(json!({"owner":"a","lineage":[4]})).err(),
        Some(RecordError::Invalid("lineage"))
    );
}
#[test]
fn host_budget() {
    let budget = BudgetConfig::try_from(json!({"tool_overrides":{"search":20}})).unwrap();
    assert_eq!(budget.tool_overrides["search"], 20);
    assert_eq!(budget.turn_budget, BudgetConfig::default().turn_budget);
    assert!(BudgetConfig::try_from(json!({"turn_budget":-2})).is_err());
}

#[test]
fn conversion_route_body() {
    use amateras_agent::gateway::platform_adapter::RouteResponse;
    let default = RouteResponse::try_from(json!({})).unwrap();
    assert!(default.body.is_empty());
    assert_eq!(default.status, 200);
    assert_eq!(
        RouteResponse::try_from(json!({"body":"応答"}))
            .unwrap()
            .body,
        "応答".as_bytes()
    );
    assert_eq!(
        RouteResponse::try_from(json!({"body":[0,255]}))
            .unwrap()
            .body,
        [0, 255]
    );
    assert!(RouteResponse::try_from(json!({"body":[256]})).is_err());
}
#[test]
fn conversion_pairs() {
    use amateras_agent::tools::connectors::targets::McpTarget;
    let t = McpTarget::try_from(json!({"name":"demo"})).unwrap();
    assert!(t.headers.is_empty() && t.env.is_empty());
    let t = McpTarget::try_from(
        json!({"name":"demo","headers":[["example","1"],["example","2"]],"env":{"MODE":"local"}}),
    )
    .unwrap();
    assert_eq!(t.headers["example"], "2");
    assert_eq!(t.env["MODE"], "local");
    assert!(McpTarget::try_from(json!({"name":"demo","env":[["bad"]]})).is_err());
}

use amateras_agent::native::records::LocalRecord;

#[test]
fn snapshot_atomic_update() {
    let mut profile = ContextProfile::try_from(json!({"name":"a","model_hint":"fast"})).unwrap();
    let before = profile.to_record().unwrap();
    for invalid in [
        json!(null),
        json!({"name":"b","guidance":false}),
        json!({"name":"b","extra":1}),
    ] {
        assert!(profile.update_fields(invalid).is_err());
        assert_eq!(profile.to_record().unwrap(), before);
    }
    profile
        .update_fields(json!({"name":"b","model_hint":null}))
        .unwrap();
    assert_eq!(profile.name, "b");
    assert!(profile.model_hint.is_none());
    assert_eq!(before["model_hint"], "fast");
}

#[test]
fn snapshot_identifier_lists() {
    let mut lineage = LocalLineage::try_from(json!({"owner":"a","lineage":["a","b"]})).unwrap();
    lineage.update_fields(json!({"lineage":["x","y"]})).unwrap();
    let data = lineage.to_record().unwrap();
    assert_eq!(data["owner"], "a");
    assert_eq!(data["lineage"], json!(["x", "y"]));
    assert_eq!(
        LocalLineage::try_from(data.clone())
            .unwrap()
            .to_record()
            .unwrap(),
        data
    );
}

#[test]
fn nested_runtime_mode() {
    use amateras_agent::agent::coding_context::RuntimeMode;
    let mut mode=RuntimeMode::try_from(json!({"profile":{"name":"coding","toolset":"coding","guidance":"brief","compact_skill_categories":["x"]},"cwd":".","surface":"cli","config_mode":"focus","model":"gpt","instructions":"x"})).unwrap();
    assert_eq!(mode.toolset_selection(&json!({})).unwrap(), ["coding"]);
    assert!(mode.compact_skill_categories().contains("x"));
    let (brief, workspace, tail) = mode.system_prompt_parts(None, "workspace");
    assert!(brief[0].contains("V4A"));
    assert_eq!(workspace, ["workspace"]);
    assert!(tail[0].contains('x'));
    assert_eq!(
        mode.update_fields(json!({"profile":{"name":2}})),
        Err(RecordError::Invalid("profile"))
    );
    assert_eq!(mode.to_record().unwrap()["profile"]["name"], "coding");
    mode.update_fields(json!({"profile":{"name":"chat"},"config_mode":"auto"}))
        .unwrap();
    assert!(mode.toolset_selection(&json!({})).is_none());
    assert_eq!(
        mode.system_prompt_parts(None, "workspace"),
        Default::default()
    );
}

#[test]
fn nested_rate_windows() {
    use amateras_agent::agent::rate_limit_tracker::RateLimitState;
    let mut state = RateLimitState::from_headers(
        &json!({"x-ratelimit-limit-requests":"100","x-ratelimit-remaining-requests":"40"}),
        "p",
        100.,
    )
    .unwrap();
    assert_eq!(state.age_seconds(120.), 20.);
    assert_eq!(state.requests_min.usage_pct(), 60.);
    let data = state.to_record().unwrap();
    assert_eq!(data["requests_min"]["remaining"], 40);
    assert_eq!(
        RateLimitState::try_from(data.clone())
            .unwrap()
            .to_record()
            .unwrap(),
        data
    );
    assert!(state
        .update_fields(json!({"tokens_min":{"remaining":"bad"}}))
        .is_err());
    state.captured_at = f64::NAN;
    assert_eq!(state.to_record(), Err(RecordError::Invalid("captured_at")));
}

mod constructors {
    use super::*;
    use amateras_agent::{
        hermes_sdk::middleware::Trace,
        native::records::{ConstructionError, DataClass, LocalRecord},
    };

    #[test]
    fn build_record_mixed_and_defaults() {
        let value = BatteryStatus::construct(vec![json!(true)], json!({"plugged":false})).unwrap();
        assert_eq!(
            value.as_tuple().unwrap(),
            vec![json!(true), Value::Null, json!(false)]
        );
        assert_eq!(
            value.replaced(json!({"percent":75})).unwrap().percent,
            Some(75)
        );
        assert_eq!(value.percent, None);
    }

    #[test]
    fn build_record_reports_duplicates_and_overflow() {
        assert!(matches!(
            BatteryStatus::construct(vec![json!(true)], json!({"available":false})),
            Err(ConstructionError::Duplicate("available"))
        ));
        assert!(matches!(
            BatteryStatus::construct(vec![Value::Null; 4], json!({})),
            Err(ConstructionError::TooManyArguments)
        ));
        assert!(matches!(
            BatteryStatus::construct(vec![], json!({})),
            Err(ConstructionError::Record(RecordError::Missing("available")))
        ));
    }

    #[test]
    fn build_record_keyword_only() {
        assert!(matches!(
            Trace::construct(vec![json!("src")], json!({})),
            Err(ConstructionError::TooManyArguments)
        ));
        let trace = Trace::construct(vec![], json!({"source":"src"})).unwrap();
        assert_eq!(
            trace.as_tuple().unwrap(),
            vec![json!("src"), Value::Null, Value::Null]
        );
    }

    #[test]
    fn assign_record_frozen_preserves_original() {
        let mut id = BackendIdentity::construct(vec![json!("demo")], json!({})).unwrap();
        assert_eq!(
            id.assign(json!({"model":"x"})),
            Err(ConstructionError::Frozen)
        );
        assert_eq!(id.replaced(json!({"model":"x"})).unwrap().model, "x");
        assert_eq!(id.model, "");
        assert!(id.replaced(json!({"unknown":0})).is_err());
    }

    #[test]
    fn assign_record_mutable_is_atomic() {
        let mut w = NonStreamWatchdogs::construct(
            vec![
                json!(2),
                json!(false),
                json!(12),
                json!(true),
                json!(4),
                json!(false),
                json!(3),
                json!(true),
            ],
            json!({}),
        )
        .unwrap();
        w.assign(json!({"codex":true})).unwrap();
        let before = w.to_record().unwrap();
        assert_eq!(before["codex"], true);
        assert!(w
            .assign(json!({"codex":false,"idle_timeout":"invalid"}))
            .is_err());
        assert_eq!(w.to_record().unwrap(), before);
    }
}
