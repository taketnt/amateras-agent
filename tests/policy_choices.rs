#[path = "transfer/branches.rs"]
pub mod fixture;
use fixture::*;
#[path = "transfer/branch_client.rs"]
pub mod client;

#[path = "transfer/compaction.rs"]
pub mod compaction;
#[path = "transfer/policy.rs"]
pub mod policy;
#[path = "transfer/reset.rs"]
pub mod reset;
use policy::*;

mod reasoning {
    use super::*;
    fn check(depth: usize, bypass: bool, level: &str, prior: &str) {
        let (db, repo, target) = ready(depth, "gui", bypass);
        let mut h = Owner {
            persistent: true,
            ..Default::default()
        };
        let mut pending = json!({"reasoning":{"request":"old"}});
        if prior == "model" {
            pending["application_id"] = json!("wait");
            pending["payload"] = json!({"model":"later","reasoning":"low"})
        }
        stage(&db, pending);
        let effort = match level {
            "reset" => Value::Null,
            "mixed" => json!(" HIGH "),
            _ => json!(level),
        };
        let p = command("reasoning", json!({"effort":effort}));
        let before = rows(&db, &target);
        let result = run(&repo, &mut h, &p).unwrap();
        assert_eq!(result["effort"], effort);
        assert_eq!(result["revision"], 1);
        assert_eq!(result["execution_generation"], 1);
        assert_eq!(
            h.events,
            ["commit", "evict", "reasoning", "schedule", "info", "update"]
        );
        let cfg = config(&db);
        assert_eq!(cfg["session_pins"]["reasoning"], level != "reset");
        assert_eq!(h.times("profile"), usize::from(level == "reset" && !bypass));
        assert_eq!(h.times("support"), usize::from(level == "persistent"));
        if level == "reset" {
            if bypass {
                assert_eq!(cfg["agent"], json!({}))
            } else {
                assert_eq!(
                    cfg["agent"],
                    json!({"reasoning_effort":"medium","reasoning_overrides":{"new":"max"}})
                )
            }
        } else {
            assert_eq!(cfg["agent"], json!({"reasoning_effort":effort}))
        }
        assert_eq!(
            deferred(&db),
            if prior == "model" {
                json!({"application_id":"wait","payload":{"model":"later"}})
            } else {
                Value::Null
            }
        );
        assert_eq!(h.published, stored(&db));
        assert_eq!(h.published["credential_ref"], "bound");
        assert_eq!(h.published["config_secret_ref"], "config-bound");
        assert_eq!(compaction::counters(&db, &target).0, 1);
        assert_eq!(rows(&db, &target), before);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_profile_none_alone, 0, false, "none", "alone");
    case!(root_profile_none_model, 0, false, "none", "model");
    case!(root_profile_minimal_alone, 0, false, "minimal", "alone");
    case!(root_profile_minimal_model, 0, false, "minimal", "model");
    case!(root_profile_low_alone, 0, false, "low", "alone");
    case!(root_profile_low_model, 0, false, "low", "model");
    case!(root_profile_medium_alone, 0, false, "medium", "alone");
    case!(root_profile_medium_model, 0, false, "medium", "model");
    case!(root_profile_high_alone, 0, false, "high", "alone");
    case!(root_profile_high_model, 0, false, "high", "model");
    case!(root_profile_xhigh_alone, 0, false, "xhigh", "alone");
    case!(root_profile_xhigh_model, 0, false, "xhigh", "model");
    case!(root_profile_max_alone, 0, false, "max", "alone");
    case!(root_profile_max_model, 0, false, "max", "model");
    case!(root_profile_ultra_alone, 0, false, "ultra", "alone");
    case!(root_profile_ultra_model, 0, false, "ultra", "model");
    case!(
        root_profile_persistent_alone,
        0,
        false,
        "persistent",
        "alone"
    );
    case!(
        root_profile_persistent_model,
        0,
        false,
        "persistent",
        "model"
    );
    case!(root_profile_disabled_alone, 0, false, "disabled", "alone");
    case!(root_profile_disabled_model, 0, false, "disabled", "model");
    case!(root_profile_false_alone, 0, false, "false", "alone");
    case!(root_profile_false_model, 0, false, "false", "model");
    case!(root_profile_mixed_alone, 0, false, "mixed", "alone");
    case!(root_profile_mixed_model, 0, false, "mixed", "model");
    case!(root_profile_reset_alone, 0, false, "reset", "alone");
    case!(root_profile_reset_model, 0, false, "reset", "model");
    case!(root_isolated_none_alone, 0, true, "none", "alone");
    case!(root_isolated_none_model, 0, true, "none", "model");
    case!(root_isolated_minimal_alone, 0, true, "minimal", "alone");
    case!(root_isolated_minimal_model, 0, true, "minimal", "model");
    case!(root_isolated_low_alone, 0, true, "low", "alone");
    case!(root_isolated_low_model, 0, true, "low", "model");
    case!(root_isolated_medium_alone, 0, true, "medium", "alone");
    case!(root_isolated_medium_model, 0, true, "medium", "model");
    case!(root_isolated_high_alone, 0, true, "high", "alone");
    case!(root_isolated_high_model, 0, true, "high", "model");
    case!(root_isolated_xhigh_alone, 0, true, "xhigh", "alone");
    case!(root_isolated_xhigh_model, 0, true, "xhigh", "model");
    case!(root_isolated_max_alone, 0, true, "max", "alone");
    case!(root_isolated_max_model, 0, true, "max", "model");
    case!(root_isolated_ultra_alone, 0, true, "ultra", "alone");
    case!(root_isolated_ultra_model, 0, true, "ultra", "model");
    case!(
        root_isolated_persistent_alone,
        0,
        true,
        "persistent",
        "alone"
    );
    case!(
        root_isolated_persistent_model,
        0,
        true,
        "persistent",
        "model"
    );
    case!(root_isolated_disabled_alone, 0, true, "disabled", "alone");
    case!(root_isolated_disabled_model, 0, true, "disabled", "model");
    case!(root_isolated_false_alone, 0, true, "false", "alone");
    case!(root_isolated_false_model, 0, true, "false", "model");
    case!(root_isolated_mixed_alone, 0, true, "mixed", "alone");
    case!(root_isolated_mixed_model, 0, true, "mixed", "model");
    case!(root_isolated_reset_alone, 0, true, "reset", "alone");
    case!(root_isolated_reset_model, 0, true, "reset", "model");
    case!(child_profile_none_alone, 1, false, "none", "alone");
    case!(child_profile_none_model, 1, false, "none", "model");
    case!(child_profile_minimal_alone, 1, false, "minimal", "alone");
    case!(child_profile_minimal_model, 1, false, "minimal", "model");
    case!(child_profile_low_alone, 1, false, "low", "alone");
    case!(child_profile_low_model, 1, false, "low", "model");
    case!(child_profile_medium_alone, 1, false, "medium", "alone");
    case!(child_profile_medium_model, 1, false, "medium", "model");
    case!(child_profile_high_alone, 1, false, "high", "alone");
    case!(child_profile_high_model, 1, false, "high", "model");
    case!(child_profile_xhigh_alone, 1, false, "xhigh", "alone");
    case!(child_profile_xhigh_model, 1, false, "xhigh", "model");
    case!(child_profile_max_alone, 1, false, "max", "alone");
    case!(child_profile_max_model, 1, false, "max", "model");
    case!(child_profile_ultra_alone, 1, false, "ultra", "alone");
    case!(child_profile_ultra_model, 1, false, "ultra", "model");
    case!(
        child_profile_persistent_alone,
        1,
        false,
        "persistent",
        "alone"
    );
    case!(
        child_profile_persistent_model,
        1,
        false,
        "persistent",
        "model"
    );
    case!(child_profile_disabled_alone, 1, false, "disabled", "alone");
    case!(child_profile_disabled_model, 1, false, "disabled", "model");
    case!(child_profile_false_alone, 1, false, "false", "alone");
    case!(child_profile_false_model, 1, false, "false", "model");
    case!(child_profile_mixed_alone, 1, false, "mixed", "alone");
    case!(child_profile_mixed_model, 1, false, "mixed", "model");
    case!(child_profile_reset_alone, 1, false, "reset", "alone");
    case!(child_profile_reset_model, 1, false, "reset", "model");
    case!(child_isolated_none_alone, 1, true, "none", "alone");
    case!(child_isolated_none_model, 1, true, "none", "model");
    case!(child_isolated_minimal_alone, 1, true, "minimal", "alone");
    case!(child_isolated_minimal_model, 1, true, "minimal", "model");
    case!(child_isolated_low_alone, 1, true, "low", "alone");
    case!(child_isolated_low_model, 1, true, "low", "model");
    case!(child_isolated_medium_alone, 1, true, "medium", "alone");
    case!(child_isolated_medium_model, 1, true, "medium", "model");
    case!(child_isolated_high_alone, 1, true, "high", "alone");
    case!(child_isolated_high_model, 1, true, "high", "model");
    case!(child_isolated_xhigh_alone, 1, true, "xhigh", "alone");
    case!(child_isolated_xhigh_model, 1, true, "xhigh", "model");
    case!(child_isolated_max_alone, 1, true, "max", "alone");
    case!(child_isolated_max_model, 1, true, "max", "model");
    case!(child_isolated_ultra_alone, 1, true, "ultra", "alone");
    case!(child_isolated_ultra_model, 1, true, "ultra", "model");
    case!(
        child_isolated_persistent_alone,
        1,
        true,
        "persistent",
        "alone"
    );
    case!(
        child_isolated_persistent_model,
        1,
        true,
        "persistent",
        "model"
    );
    case!(child_isolated_disabled_alone, 1, true, "disabled", "alone");
    case!(child_isolated_disabled_model, 1, true, "disabled", "model");
    case!(child_isolated_false_alone, 1, true, "false", "alone");
    case!(child_isolated_false_model, 1, true, "false", "model");
    case!(child_isolated_mixed_alone, 1, true, "mixed", "alone");
    case!(child_isolated_mixed_model, 1, true, "mixed", "model");
    case!(child_isolated_reset_alone, 1, true, "reset", "alone");
    case!(child_isolated_reset_model, 1, true, "reset", "model");
    case!(grandchild_profile_none_alone, 2, false, "none", "alone");
    case!(grandchild_profile_none_model, 2, false, "none", "model");
    case!(
        grandchild_profile_minimal_alone,
        2,
        false,
        "minimal",
        "alone"
    );
    case!(
        grandchild_profile_minimal_model,
        2,
        false,
        "minimal",
        "model"
    );
    case!(grandchild_profile_low_alone, 2, false, "low", "alone");
    case!(grandchild_profile_low_model, 2, false, "low", "model");
    case!(grandchild_profile_medium_alone, 2, false, "medium", "alone");
    case!(grandchild_profile_medium_model, 2, false, "medium", "model");
    case!(grandchild_profile_high_alone, 2, false, "high", "alone");
    case!(grandchild_profile_high_model, 2, false, "high", "model");
    case!(grandchild_profile_xhigh_alone, 2, false, "xhigh", "alone");
    case!(grandchild_profile_xhigh_model, 2, false, "xhigh", "model");
    case!(grandchild_profile_max_alone, 2, false, "max", "alone");
    case!(grandchild_profile_max_model, 2, false, "max", "model");
    case!(grandchild_profile_ultra_alone, 2, false, "ultra", "alone");
    case!(grandchild_profile_ultra_model, 2, false, "ultra", "model");
    case!(
        grandchild_profile_persistent_alone,
        2,
        false,
        "persistent",
        "alone"
    );
    case!(
        grandchild_profile_persistent_model,
        2,
        false,
        "persistent",
        "model"
    );
    case!(
        grandchild_profile_disabled_alone,
        2,
        false,
        "disabled",
        "alone"
    );
    case!(
        grandchild_profile_disabled_model,
        2,
        false,
        "disabled",
        "model"
    );
    case!(grandchild_profile_false_alone, 2, false, "false", "alone");
    case!(grandchild_profile_false_model, 2, false, "false", "model");
    case!(grandchild_profile_mixed_alone, 2, false, "mixed", "alone");
    case!(grandchild_profile_mixed_model, 2, false, "mixed", "model");
    case!(grandchild_profile_reset_alone, 2, false, "reset", "alone");
    case!(grandchild_profile_reset_model, 2, false, "reset", "model");
    case!(grandchild_isolated_none_alone, 2, true, "none", "alone");
    case!(grandchild_isolated_none_model, 2, true, "none", "model");
    case!(
        grandchild_isolated_minimal_alone,
        2,
        true,
        "minimal",
        "alone"
    );
    case!(
        grandchild_isolated_minimal_model,
        2,
        true,
        "minimal",
        "model"
    );
    case!(grandchild_isolated_low_alone, 2, true, "low", "alone");
    case!(grandchild_isolated_low_model, 2, true, "low", "model");
    case!(grandchild_isolated_medium_alone, 2, true, "medium", "alone");
    case!(grandchild_isolated_medium_model, 2, true, "medium", "model");
    case!(grandchild_isolated_high_alone, 2, true, "high", "alone");
    case!(grandchild_isolated_high_model, 2, true, "high", "model");
    case!(grandchild_isolated_xhigh_alone, 2, true, "xhigh", "alone");
    case!(grandchild_isolated_xhigh_model, 2, true, "xhigh", "model");
    case!(grandchild_isolated_max_alone, 2, true, "max", "alone");
    case!(grandchild_isolated_max_model, 2, true, "max", "model");
    case!(grandchild_isolated_ultra_alone, 2, true, "ultra", "alone");
    case!(grandchild_isolated_ultra_model, 2, true, "ultra", "model");
    case!(
        grandchild_isolated_persistent_alone,
        2,
        true,
        "persistent",
        "alone"
    );
    case!(
        grandchild_isolated_persistent_model,
        2,
        true,
        "persistent",
        "model"
    );
    case!(
        grandchild_isolated_disabled_alone,
        2,
        true,
        "disabled",
        "alone"
    );
    case!(
        grandchild_isolated_disabled_model,
        2,
        true,
        "disabled",
        "model"
    );
    case!(grandchild_isolated_false_alone, 2, true, "false", "alone");
    case!(grandchild_isolated_false_model, 2, true, "false", "model");
    case!(grandchild_isolated_mixed_alone, 2, true, "mixed", "alone");
    case!(grandchild_isolated_mixed_model, 2, true, "mixed", "model");
    case!(grandchild_isolated_reset_alone, 2, true, "reset", "alone");
    case!(grandchild_isolated_reset_model, 2, true, "reset", "model");
}
mod model {
    use super::*;
    fn check(depth: usize, pick: &str, pending: &str) {
        let (db, repo, target) = ready(depth, "tui", false);
        let mut h = Owner {
            persistent: true,
            ..Default::default()
        };
        if pending != "none" {
            let mut v = json!({"reasoning":"high"});
            if pending == "both" {
                v["application_id"] = json!("later");
                v["payload"] = json!({"model":"old"})
            }
            stage(&db, v)
        }
        let mut p = standard("model");
        match pick {
            "provider" => p["payload"]["provider"] = json!("custom"),
            "reset" => p["payload"]["model"] = json!(" ReSeT "),
            "combined" => p["payload"]["reasoning"] = json!("ultra"),
            "persistent" => p["payload"]["reasoning"] = json!("persistent"),
            _ => {}
        }
        let before = rows(&db, &target);
        let reply = run(&repo, &mut h, &p).unwrap();
        let name = if pick == "reset" {
            "profile-default"
        } else {
            "next"
        };
        let provider = if pick == "provider" {
            "custom"
        } else {
            "local"
        };
        assert_eq!(reply["model"], name);
        assert_eq!(reply["provider"], provider);
        let cfg = config(&db);
        assert_eq!(
            cfg["model"],
            json!({"default":name,"provider":provider,"context_length":4096,"extra":"preserved"})
        );
        assert_eq!(stored(&db)["model"], name);
        let pair: (String, String) = db
            .query_row(
                "SELECT model,json_extract(model_config,'$.provider') FROM sessions WHERE id=?",
                [&target],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert_eq!(pair, (name.into(), provider.into()));
        let combined = matches!(pick, "combined" | "persistent");
        assert_eq!(h.events.contains(&"reasoning"), combined);
        if combined {
            assert_eq!(reply["effort"], p["payload"]["reasoning"]);
            assert_eq!(cfg["agent"]["reasoning_effort"], reply["effort"])
        }
        assert_eq!(
            deferred(&db),
            if !combined && pending != "none" {
                json!({"reasoning":"high"})
            } else {
                Value::Null
            }
        );
        assert_eq!(rows(&db, &target), before);
        assert_eq!(h.times("model"), 1);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_simple_none, 0, "simple", "none");
    case!(root_simple_reasoning, 0, "simple", "reasoning");
    case!(root_simple_both, 0, "simple", "both");
    case!(root_provider_none, 0, "provider", "none");
    case!(root_provider_reasoning, 0, "provider", "reasoning");
    case!(root_provider_both, 0, "provider", "both");
    case!(root_reset_none, 0, "reset", "none");
    case!(root_reset_reasoning, 0, "reset", "reasoning");
    case!(root_reset_both, 0, "reset", "both");
    case!(root_combined_none, 0, "combined", "none");
    case!(root_combined_reasoning, 0, "combined", "reasoning");
    case!(root_combined_both, 0, "combined", "both");
    case!(root_persistent_none, 0, "persistent", "none");
    case!(root_persistent_reasoning, 0, "persistent", "reasoning");
    case!(root_persistent_both, 0, "persistent", "both");
    case!(child_simple_none, 1, "simple", "none");
    case!(child_simple_reasoning, 1, "simple", "reasoning");
    case!(child_simple_both, 1, "simple", "both");
    case!(child_provider_none, 1, "provider", "none");
    case!(child_provider_reasoning, 1, "provider", "reasoning");
    case!(child_provider_both, 1, "provider", "both");
    case!(child_reset_none, 1, "reset", "none");
    case!(child_reset_reasoning, 1, "reset", "reasoning");
    case!(child_reset_both, 1, "reset", "both");
    case!(child_combined_none, 1, "combined", "none");
    case!(child_combined_reasoning, 1, "combined", "reasoning");
    case!(child_combined_both, 1, "combined", "both");
    case!(child_persistent_none, 1, "persistent", "none");
    case!(child_persistent_reasoning, 1, "persistent", "reasoning");
    case!(child_persistent_both, 1, "persistent", "both");
    case!(grandchild_simple_none, 2, "simple", "none");
    case!(grandchild_simple_reasoning, 2, "simple", "reasoning");
    case!(grandchild_simple_both, 2, "simple", "both");
    case!(grandchild_provider_none, 2, "provider", "none");
    case!(grandchild_provider_reasoning, 2, "provider", "reasoning");
    case!(grandchild_provider_both, 2, "provider", "both");
    case!(grandchild_reset_none, 2, "reset", "none");
    case!(grandchild_reset_reasoning, 2, "reset", "reasoning");
    case!(grandchild_reset_both, 2, "reset", "both");
    case!(grandchild_combined_none, 2, "combined", "none");
    case!(grandchild_combined_reasoning, 2, "combined", "reasoning");
    case!(grandchild_combined_both, 2, "combined", "both");
    case!(grandchild_persistent_none, 2, "persistent", "none");
    case!(
        grandchild_persistent_reasoning,
        2,
        "persistent",
        "reasoning"
    );
    case!(grandchild_persistent_both, 2, "persistent", "both");
}
mod confirm {
    use super::*;
    fn check(depth: usize, change: &str) {
        use client::SessionRuntimeRepository;
        let (db, repo, _) = ready(depth, "cli", false);
        let mut h = Owner {
            warnings: vec![
                json!({"kind":"first","message":"a"}),
                json!({"kind":"second","message":"b"}),
            ],
            ..Default::default()
        };
        let mut p = standard("model");
        let original = stored(&db);
        let first = run(&repo, &mut h, &p).unwrap();
        assert_eq!(first["status"], "confirmation_required");
        assert_eq!(first["confirm_message"], "a\nb");
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
        assert_eq!(original, stored(&db));
        assert_eq!(h.events, ["release"]);
        p["payload"]["confirm"] = first["confirm"].clone();
        match change {
            "stale" => p["payload"]["model"] = json!("other"),
            "provider" => p["payload"]["provider"] = json!("other"),
            "url" => {
                h.route = Some(
                    json!({"new_model":"next","target_provider":"local","base_url":"https://new.invalid"}),
                )
            }
            "mode" => {
                h.route =
                    Some(json!({"new_model":"next","target_provider":"local","api_mode":"chat"}))
            }
            "kind" => h.warnings[0]["kind"] = json!("third"),
            "reordered" => h.warnings.reverse(),
            _ => {}
        }
        let next = run(&repo, &mut h, &p).unwrap();
        if matches!(change, "exact" | "reordered") {
            assert_eq!(next["revision"], 1);
            assert_eq!(h.times("bind"), 1)
        } else {
            assert_eq!(next["status"], "confirmation_required");
            assert_ne!(first["confirm"], next["confirm"]);
            assert_eq!(original, stored(&db))
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_exact, 0, "exact");
    case!(root_stale, 0, "stale");
    case!(root_provider, 0, "provider");
    case!(root_url, 0, "url");
    case!(root_mode, 0, "mode");
    case!(root_kind, 0, "kind");
    case!(root_reordered, 0, "reordered");
    case!(child_exact, 1, "exact");
    case!(child_stale, 1, "stale");
    case!(child_provider, 1, "provider");
    case!(child_url, 1, "url");
    case!(child_mode, 1, "mode");
    case!(child_kind, 1, "kind");
    case!(child_reordered, 1, "reordered");
    case!(grandchild_exact, 2, "exact");
    case!(grandchild_stale, 2, "stale");
    case!(grandchild_provider, 2, "provider");
    case!(grandchild_url, 2, "url");
    case!(grandchild_mode, 2, "mode");
    case!(grandchild_kind, 2, "kind");
    case!(grandchild_reordered, 2, "reordered");
}
mod route_rejection {
    use super::*;
    fn check(depth: usize, reason: &str) {
        use client::SessionRuntimeRepository;
        let (db, repo, _) = ready(depth, "gui", reason == "reset_bypass");
        let mut h = Owner::default();
        let mut p = standard("model");
        let mut route = json!({"new_model":"next","target_provider":"local"});
        match reason {
            "empty" => route = Value::Null,
            "model" => route["new_model"] = json!(" "),
            "provider" => route["target_provider"] = json!(" "),
            "credentials" => route["base_url"] = json!("https://user@example.invalid"),
            "query" => route["base_url"] = json!("https://example.invalid/?key=private"),
            "fragment" => route["base_url"] = json!("https://example.invalid/#secret"),
            "nous" => route["target_provider"] = json!(" NOUS "),
            "persistent" => p = command("reasoning", json!({"effort":" PERSISTENT "})),
            "persistent_model" => p["payload"]["reasoning"] = json!(" PERSISTENT "),
            "reset_reasoning" => p["payload"] = json!({"model":"reset","reasoning":"low"}),
            "reset_bypass" => p["payload"] = json!({"model":"reset"}),
            _ => p["payload"]["reasoning"] = json!("bogus"),
        }
        h.route = Some(route);
        let original = stored(&db);
        let err = run(&repo, &mut h, &p).unwrap_err();
        assert_eq!(
            err.reason,
            if matches!(
                reason,
                "persistent"
                    | "persistent_model"
                    | "reset_reasoning"
                    | "reset_bypass"
                    | "unrecognized"
            ) {
                "invalid_params"
            } else {
                "model_resolution_failed"
            }
        );
        assert_eq!(original, stored(&db));
        assert_eq!(h.times("bind"), 0);
        assert!(!repo.has_mutation_receipt("owner", &root(), "copy").unwrap());
        if reason == "reset_bypass" {
            assert_eq!(h.times("profile"), 0)
        }
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(root_empty, 0, "empty");
    case!(root_model, 0, "model");
    case!(root_provider, 0, "provider");
    case!(root_credentials, 0, "credentials");
    case!(root_query, 0, "query");
    case!(root_fragment, 0, "fragment");
    case!(root_nous, 0, "nous");
    case!(root_persistent, 0, "persistent");
    case!(root_persistent_model, 0, "persistent_model");
    case!(root_reset_reasoning, 0, "reset_reasoning");
    case!(root_reset_bypass, 0, "reset_bypass");
    case!(root_unrecognized, 0, "unrecognized");
    case!(child_empty, 1, "empty");
    case!(child_model, 1, "model");
    case!(child_provider, 1, "provider");
    case!(child_credentials, 1, "credentials");
    case!(child_query, 1, "query");
    case!(child_fragment, 1, "fragment");
    case!(child_nous, 1, "nous");
    case!(child_persistent, 1, "persistent");
    case!(child_persistent_model, 1, "persistent_model");
    case!(child_reset_reasoning, 1, "reset_reasoning");
    case!(child_reset_bypass, 1, "reset_bypass");
    case!(child_unrecognized, 1, "unrecognized");
    case!(grandchild_empty, 2, "empty");
    case!(grandchild_model, 2, "model");
    case!(grandchild_provider, 2, "provider");
    case!(grandchild_credentials, 2, "credentials");
    case!(grandchild_query, 2, "query");
    case!(grandchild_fragment, 2, "fragment");
    case!(grandchild_nous, 2, "nous");
    case!(grandchild_persistent, 2, "persistent");
    case!(grandchild_persistent_model, 2, "persistent_model");
    case!(grandchild_reset_reasoning, 2, "reset_reasoning");
    case!(grandchild_reset_bypass, 2, "reset_bypass");
    case!(grandchild_unrecognized, 2, "unrecognized");
}
mod credential_boundary {
    use super::*;
    fn check(op: &str, guard: &str) {
        use client::*;
        struct NotOwner;
        impl RuntimeOwnership for NotOwner {
            fn assert_profile_owner(&self) -> Result<(), PersistenceError> {
                Err(AuthorityRefusal::new("owner_lost").into())
            }
            fn same_history_owner(&self, _: &str, _: &str, _: Option<&OwnerRule>) -> bool {
                false
            }
        }
        let (db, repo, _) = ready(0, "acp", false);
        let mut h = Owner::default();
        let mut a = actor(&["read", "control"]);
        let mut profile = "work";
        let offline = SQLiteSessionRuntimeRepository::new(database(), Box::new(NotOwner)).unwrap();
        let repo = match guard {
            "no_owner" => &offline,
            "subject" => {
                a = AuthorityConnection::new(
                    "work",
                    "inst",
                    &json!({"user_id":"other","capabilities":["session:read","session:control"]}),
                    false,
                )
                .unwrap();
                a.attach(&root(), 0, |_, _, _| true).unwrap();
                &repo
            }
            "profile" => {
                profile = "else";
                &repo
            }
            "no_read" => {
                a = actor(&["control"]);
                &repo
            }
            _ => {
                a = actor(&["read"]);
                &repo
            }
        };
        let before = stored(&db);
        let reason = policy_session(repo, 4, profile, &a, &standard(op), &mut h)
            .unwrap_err()
            .reason;
        assert_eq!(
            reason,
            if guard == "no_owner" {
                "owner_lost"
            } else {
                "permission_denied"
            }
        );
        assert!(h.calls.borrow().iter().all(|s| *s == "check"));
        assert!(h.events.is_empty());
        assert_eq!(stored(&db), before);
    }
    macro_rules! case{($name:ident,$($arg:expr),+)=>{#[test]fn $name(){check($($arg),+)}}}
    case!(model_subject, "model", "subject");
    case!(model_no_owner, "model", "no_owner");
    case!(model_profile, "model", "profile");
    case!(model_no_read, "model", "no_read");
    case!(model_no_control, "model", "no_control");
    case!(reasoning_subject, "reasoning", "subject");
    case!(reasoning_no_owner, "reasoning", "no_owner");
    case!(reasoning_profile, "reasoning", "profile");
    case!(reasoning_no_read, "reasoning", "no_read");
    case!(reasoning_no_control, "reasoning", "no_control");
    case!(workspace_subject, "workspace", "subject");
    case!(workspace_no_owner, "workspace", "no_owner");
    case!(workspace_profile, "workspace", "profile");
    case!(workspace_no_read, "workspace", "no_read");
    case!(workspace_no_control, "workspace", "no_control");
    case!(edit_policy_subject, "edit_policy", "subject");
    case!(edit_policy_no_owner, "edit_policy", "no_owner");
    case!(edit_policy_profile, "edit_policy", "profile");
    case!(edit_policy_no_read, "edit_policy", "no_read");
    case!(edit_policy_no_control, "edit_policy", "no_control");
    case!(editor_mcp_subject, "editor_mcp", "subject");
    case!(editor_mcp_no_owner, "editor_mcp", "no_owner");
    case!(editor_mcp_profile, "editor_mcp", "profile");
    case!(editor_mcp_no_read, "editor_mcp", "no_read");
    case!(editor_mcp_no_control, "editor_mcp", "no_control");
}
