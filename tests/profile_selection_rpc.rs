#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/profile_editor.rs"]
pub mod editor;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/profile_settings.rs"]
pub mod support;
use fixture::json;
use fixture::Value;
use support::*;
fn pick(name: &str) -> Value {
    json!({"model":name,"provider":"anthropic"})
}
#[test]
fn initial_pin_from_authoritative_catalog() {
    let mut f = setup();
    f.applied(
        json!({"model":" alpha ","provider":" Anthropic "}),
        "model",
        true,
    );
    assert_eq!(
        f.config()["model"],
        json!({"provider":"anthropic","default":"alpha"})
    );
    assert_eq!(
        f.send(editor::INFO, json!({}))["result"]["model"],
        f.config()["model"]
    );
}
#[test]
fn idempotent_selection_preserves_bytes() {
    let mut f = setup();
    let raw =
        "# untouched\nmodel:\n  provider: anthropic\n  default: alpha\n  context_length: 1000\n";
    f.seed(raw);
    f.applied(pick("alpha"), "model", true);
    assert_eq!(fs::read_to_string(f.path()).unwrap(), raw);
    assert_eq!(f.count(), 0);
}
#[test]
fn incomplete_or_unknown_selection() {
    for p in [
        json!({"model":"alpha"}),
        json!({"provider":"anthropic"}),
        pick(""),
        pick("unknown"),
        pick("ALPHA"),
        pick("bad\nname"),
        json!({"model":"alpha","provider":"other"}),
    ] {
        let mut f = setup();
        f.applied(p, "model", false);
        assert!(!f.path().exists());
        assert_eq!(f.count(), 0);
    }
}
#[test]
fn empty_catalog_is_not_permission() {
    let mut f = setup();
    f.runtime
        .settings
        .models
        .get_mut("anthropic")
        .unwrap()
        .ids
        .clear();
    f.applied(pick("alpha"), "model", false);
}
#[test]
fn unchanged_route_retains_options() {
    let mut f = setup();
    f.seed("model:\n  provider: anthropic\n  default: old\n  context_length: 1234\n  api_mode: messages\nother: true\n");
    f.applied(pick("beta"), "model", true);
    let cfg = f.config();
    assert_eq!(cfg["model"]["context_length"], 1234);
    assert_eq!(cfg["model"]["api_mode"], "messages");
    assert_eq!(cfg["other"], true);
}
#[test]
fn changed_provider_does_not_transfer_route_options() {
    let mut f = setup();
    f.seed("model:\n  provider: custom\n  default: old\n  base_url: https://old.invalid\n  headers:\n    X-Example: old\n  context_length: 3000\n  switch_context_confirm_tokens: 7\n");
    f.applied(pick("alpha"), "model", true);
    assert_eq!(
        f.config()["model"],
        json!({"default":"alpha","provider":"anthropic","switch_context_confirm_tokens":7})
    );
}
#[test]
fn same_provider_new_endpoint_discards_old_headers() {
    let mut f = setup();
    f.seed("model:\n  provider: anthropic\n  default: old\n  headers:\n    X-Example: old\n");
    f.runtime
        .settings
        .models
        .get_mut("anthropic")
        .unwrap()
        .base_url = Some("https://new.invalid/v1".into());
    f.applied(pick("alpha"), "model", true);
    let cfg = f.config();
    assert_eq!(cfg["model"]["base_url"], "https://new.invalid/v1");
    assert!(cfg["model"].get("headers").is_none());
}
#[test]
fn custom_endpoint_required() {
    let mut f = setup();
    f.runtime.settings.models.insert(
        "custom".into(),
        ModelCatalog {
            ids: vec!["local demo".into()],
            base_url: None,
        },
    );
    let p = json!({"model":"local demo","provider":"custom"});
    f.applied(p.clone(), "model", false);
    f.runtime
        .settings
        .models
        .get_mut("custom")
        .unwrap()
        .base_url = Some("http://127.0.0.1:12345/v1".into());
    f.applied(p, "model", true);
    assert_eq!(f.config()["model"]["default"], "local demo");
}
#[test]
fn credential_bearing_endpoint_not_persisted() {
    let mut f = setup();
    f.runtime
        .settings
        .models
        .get_mut("anthropic")
        .unwrap()
        .base_url = Some("https://user:private@host.invalid".into());
    let r = f.edit(pick("alpha"));
    assert_eq!(r["ok"], false);
    assert!(!r.to_string().contains("private"));
    assert!(!f.path().exists());
}
#[test]
fn warning_requires_explicit_confirmation() {
    let mut f = setup();
    let mut p = pick("alpha-contributor");
    let r = f.edit(p.clone());
    assert_eq!(r["confirm_required"], true);
    assert!(r["confirm_message"].is_string());
    assert!(r["applied"].get("model").is_none());
    assert!(!f.path().exists());
    p["confirm_expensive_model"] = json!(" YES ");
    f.applied(p, "model", true);
    assert_eq!(f.count(), 1);
}
#[test]
fn false_confirmation_does_not_override_policy() {
    let mut f = setup();
    let mut p = pick("alpha-contributor");
    p["confirm_expensive_model"] = json!("false");
    assert_eq!(f.edit(p)["confirm_required"], true);
    assert_eq!(f.count(), 0);
}
#[test]
fn largest_affected_conversation() {
    let mut f = setup();
    f.context(500_000, "alpha");
    f.context(140_000, "beta");
    f.context(125_000, "other");
    let r = f.edit(pick("alpha"));
    let msg = r["confirm_message"].as_str().unwrap();
    assert!(msg.contains("140,000"));
    assert!(!msg.contains("500,000"));
    assert!(!f.path().exists());
}
#[test]
fn same_model_skips_context_warning() {
    let mut f = setup();
    f.context(130_000, "alpha");
    f.applied(pick("alpha"), "model", true);
}
#[test]
fn configured_threshold_is_inclusive() {
    let mut f = setup();
    f.seed("model:\n  switch_context_confirm_tokens: 42\n");
    f.context(42, "beta");
    assert_eq!(f.edit(pick("alpha"))["confirm_required"], true);
}
#[test]
fn zero_disables_only_context_check() {
    let mut f = setup();
    f.seed("model:\n  switch_context_confirm_tokens: 0\n");
    f.context(999_999, "beta");
    f.applied(pick("alpha"), "model", true);
    assert_eq!(f.edit(pick("alpha-contributor"))["confirm_required"], true);
}
#[test]
fn combines_policy_and_context_warning() {
    let mut f = setup();
    f.context(200_000, "alpha");
    let v = f.edit(pick("alpha-contributor"));
    let msg = v["confirm_message"].as_str().unwrap();
    assert!(msg.contains("200,000"));
    assert!(msg.to_lowercase().contains("train"));
    assert_eq!(f.count(), 0);
}
#[test]
fn pending_model_does_not_block_skills() {
    let mut f = setup();
    let mut p = pick("alpha-contributor");
    p["disabled_skills"] = json!(["x"]);
    let v = f.edit(p);
    assert_eq!(v["confirm_required"], true);
    assert_eq!(v["applied"], json!({"skills":true}));
    assert_eq!(f.config(), json!({"skills":{"disabled":["x"]}}));
}
#[test]
fn confirm_does_not_bypass_catalog() {
    let mut f = setup();
    let mut p = pick("missing");
    p["confirm_expensive_model"] = json!(true);
    f.applied(p, "model", false);
}
#[test]
fn locked_model_section_does_not_write() {
    for key in ["model", "model.default", "model.provider"] {
        let mut f = setup();
        f.lock(key);
        f.applied(pick("alpha"), "model", false);
        assert!(!f.path().exists());
    }
}
#[test]
fn denied_proposal_is_not_saved() {
    let mut f = setup();
    f.runtime.approve = false;
    f.error(pick("alpha"), "permission_denied");
    assert_eq!(f.count(), 1);
    assert!(!f.path().exists());
}
#[test]
fn lease_lost_after_approval() {
    let mut f = setup();
    f.runtime.retire = true;
    f.error(pick("beta"), "permission_denied");
    assert!(!f.path().exists());
}
#[test]
fn concurrent_creation_wins() {
    let mut f = setup();
    f.runtime.race = true;
    f.error(pick("alpha"), "profile_configuration_failed");
    assert_eq!(f.config(), json!({"other":"changed"}));
}
#[test]
fn concurrent_replacement_wins() {
    let mut f = setup();
    f.seed("other: old\n");
    f.runtime.race = true;
    f.error(pick("beta"), "profile_configuration_failed");
    assert_eq!(f.config()["other"], "changed");
}
#[test]
fn malformed_yaml_preserved() {
    let mut f = setup();
    let raw = "model: [unterminated";
    f.seed(raw);
    f.error(pick("alpha"), "profile_configuration_failed");
    assert_eq!(fs::read_to_string(f.path()).unwrap(), raw);
    assert_eq!(f.count(), 0);
}
#[test]
fn disabled_host_preserves_editor_fallback() {
    let mut f = setup();
    f.runtime.mounted = false;
    f.applied(pick("alpha"), "model", false);
    assert_eq!(f.count(), 0);
}
#[cfg(unix)]
#[test]
fn linked_config_not_read_or_written() {
    let mut f = setup();
    let path = f.app.dir.join("outside");
    fs::write(&path, "private: true").unwrap();
    std::os::unix::fs::symlink(&path, f.path()).unwrap();
    f.error(pick("alpha"), "profile_configuration_failed");
    assert_eq!(fs::read_to_string(path).unwrap(), "private: true");
    assert_eq!(f.count(), 0);
}
