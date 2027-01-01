use amateras_agent::hermes_cli::credential_lifecycle::*;
use serde_json::{json, Value};
const KEY: &str = "DEMO_API_KEY";
const OLD: &str = "old-private-secret";
const NEW: &str = "new-private-secret";
fn fixture() -> Credentials {
    let mut s = Credentials::default();
    s.variables.insert(KEY.into(), OLD.into());
    s.config = json!({"model":{"api_key":OLD,"name":"demo"},"providers":{"first":{"api_key":OLD,"api":"url"}}});
    s.pool = json!({"first":[{"source":"env:DEMO_API_KEY"},{"source":"manual"}],"second":[{"source":"env:DEMO_API_KEY"}]});
    s.model_cache.insert("first".into(), json!("one"));
    s.model_cache.insert("other".into(), json!("other"));
    s
}
fn remove(s: &Credentials) -> Change {
    s.prepare(KEY, None, &["third".into(), "first".into()])
        .unwrap()
}

mod names {
    use super::*;
    #[test]
    fn empty() {
        assert!(!permitted_name(""))
    }
    #[test]
    fn space() {
        assert!(!permitted_name(" A"))
    }
    #[test]
    fn digit() {
        assert!(!permitted_name("1VAR"))
    }
    #[test]
    fn newline() {
        assert!(!permitted_name("A\nB"))
    }
    #[test]
    fn equals() {
        assert!(!permitted_name("A=B"))
    }
    #[test]
    fn dot() {
        assert!(!permitted_name("A.B"))
    }
    #[test]
    fn dash() {
        assert!(!permitted_name("A-B"))
    }
    #[test]
    fn nonascii() {
        assert!(!permitted_name("名前"))
    }
    #[test]
    fn nul() {
        assert!(!permitted_name("X\0Y"))
    }
    #[test]
    fn loader() {
        assert!(!permitted_name("LD_PRELOAD"))
    }
    #[test]
    fn apple() {
        assert!(!permitted_name("DYLD_LIBRARY_PATH"))
    }
    #[test]
    fn git() {
        assert!(!permitted_name("GIT_CONFIG_COUNT"))
    }
    #[test]
    fn runtime() {
        assert!(!permitted_name("NODE_OPTIONS"))
    }
    #[test]
    fn path() {
        assert!(!permitted_name("PATH"))
    }
    #[test]
    fn home() {
        assert!(!permitted_name("HOME"))
    }
    #[test]
    fn lower() {
        assert!(!permitted_name("home"))
    }
    #[test]
    fn shell() {
        assert!(!permitted_name("SHELL"))
    }
    #[test]
    fn shell_start() {
        assert!(!permitted_name("BASH_ENV"))
    }
    #[test]
    fn dir() {
        assert!(!permitted_name("ZDOTDIR"))
    }
    #[test]
    fn interpreter() {
        assert!(!permitted_name("PYTHONPATH"))
    }
    #[test]
    fn wrapper() {
        assert!(!permitted_name("RUSTC_WRAPPER"))
    }
    #[test]
    fn profile() {
        assert!(!permitted_name("AMATERAS_HOME"))
    }
    #[test]
    fn askpass() {
        assert!(!permitted_name("SSH_ASKPASS"))
    }
    #[test]
    fn custom() {
        assert!(permitted_name("EXAMPLE"))
    }
    #[test]
    fn lowercase() {
        assert!(permitted_name("local_value"))
    }
    #[test]
    fn underscore() {
        assert!(permitted_name("_NAME"))
    }
    #[test]
    fn digit_suffix() {
        assert!(permitted_name("A1"))
    }
    #[test]
    fn key() {
        assert!(permitted_name("API_KEY"))
    }
}

mod mirrors {
    use super::*;
    #[test]
    fn model() {
        let mut cfg = json!({"model":{"api_key":"old"}});
        assert_eq!(
            reconcile_mirrors(&mut cfg, "old", Some("new")),
            ["model.api_key"]
        );
        assert!(!cfg.to_string().contains("old"));
        assert_eq!(reconcile_mirrors(&mut cfg, "new", None), ["model.api_key"]);
        assert!(!cfg.to_string().contains("new"))
    }
    #[test]
    fn legacy_model() {
        let mut cfg = json!({"model":{"api":"old"}});
        assert_eq!(
            reconcile_mirrors(&mut cfg, "old", Some("new")),
            ["model.api"]
        );
        assert!(!cfg.to_string().contains("old"));
        assert_eq!(reconcile_mirrors(&mut cfg, "new", None), ["model.api"]);
        assert!(!cfg.to_string().contains("new"))
    }
    #[test]
    fn task() {
        let mut cfg = json!({"auxiliary":{"vision":{"api_key":"old"}}});
        assert_eq!(
            reconcile_mirrors(&mut cfg, "old", Some("new")),
            ["auxiliary.vision.api_key"]
        );
        assert!(!cfg.to_string().contains("old"));
        assert_eq!(
            reconcile_mirrors(&mut cfg, "new", None),
            ["auxiliary.vision.api_key"]
        );
        assert!(!cfg.to_string().contains("new"))
    }
    #[test]
    fn legacy_task() {
        let mut cfg = json!({"auxiliary":{"voice":{"api":"old"}}});
        assert_eq!(
            reconcile_mirrors(&mut cfg, "old", Some("new")),
            ["auxiliary.voice.api"]
        );
        assert!(!cfg.to_string().contains("old"));
        assert_eq!(
            reconcile_mirrors(&mut cfg, "new", None),
            ["auxiliary.voice.api"]
        );
        assert!(!cfg.to_string().contains("new"))
    }
    #[test]
    fn named() {
        let mut cfg = json!({"providers":{"demo":{"api_key":"old"}}});
        assert_eq!(
            reconcile_mirrors(&mut cfg, "old", Some("new")),
            ["providers.demo.api_key"]
        );
        assert!(!cfg.to_string().contains("old"));
        assert_eq!(
            reconcile_mirrors(&mut cfg, "new", None),
            ["providers.demo.api_key"]
        );
        assert!(!cfg.to_string().contains("new"))
    }
    #[test]
    fn map() {
        let mut cfg = json!({"custom_providers":{"a":{"api_key":"old"}}});
        assert_eq!(
            reconcile_mirrors(&mut cfg, "old", Some("new")),
            ["custom_providers.a.api_key"]
        );
        assert!(!cfg.to_string().contains("old"));
        assert_eq!(
            reconcile_mirrors(&mut cfg, "new", None),
            ["custom_providers.a.api_key"]
        );
        assert!(!cfg.to_string().contains("new"))
    }
    #[test]
    fn list() {
        let mut cfg = json!({"custom_providers":[{"api_key":"old"}]});
        assert_eq!(
            reconcile_mirrors(&mut cfg, "old", Some("new")),
            ["custom_providers.0.api_key"]
        );
        assert!(!cfg.to_string().contains("old"));
        assert_eq!(
            reconcile_mirrors(&mut cfg, "new", None),
            ["custom_providers.0.api_key"]
        );
        assert!(!cfg.to_string().contains("new"))
    }
    #[test]
    fn old_list() {
        let mut cfg = json!({"custom_providers":[null,{"api":"old"}]});
        assert_eq!(
            reconcile_mirrors(&mut cfg, "old", Some("new")),
            ["custom_providers.1.api"]
        );
        assert!(!cfg.to_string().contains("old"));
        assert_eq!(
            reconcile_mirrors(&mut cfg, "new", None),
            ["custom_providers.1.api"]
        );
        assert!(!cfg.to_string().contains("new"))
    }
    #[test]
    fn legacy_address() {
        let mut cfg = json!({"providers":{"a":{"api":"old"}}});
        let before = cfg.clone();
        assert!(reconcile_mirrors(&mut cfg, "old", None).is_empty());
        assert_eq!(cfg, before)
    }
    #[test]
    fn unrelated() {
        let mut cfg = json!({"other":{"api_key":"old"}});
        let before = cfg.clone();
        assert!(reconcile_mirrors(&mut cfg, "old", None).is_empty());
        assert_eq!(cfg, before)
    }
    #[test]
    fn substring() {
        let mut cfg = json!({"model":{"api_key":"older"}});
        let before = cfg.clone();
        assert!(reconcile_mirrors(&mut cfg, "old", None).is_empty());
        assert_eq!(cfg, before)
    }
    #[test]
    fn other() {
        let mut cfg = json!({"model":{"api_key":"different"}});
        let before = cfg.clone();
        assert!(reconcile_mirrors(&mut cfg, "old", None).is_empty());
        assert_eq!(cfg, before)
    }
    #[test]
    fn not_string() {
        let mut cfg = json!({"model":{"api_key":22}});
        let before = cfg.clone();
        assert!(reconcile_mirrors(&mut cfg, "old", None).is_empty());
        assert_eq!(cfg, before)
    }
    #[test]
    fn malformed() {
        let mut cfg = json!({"model":"old"});
        let before = cfg.clone();
        assert!(reconcile_mirrors(&mut cfg, "old", None).is_empty());
        assert_eq!(cfg, before)
    }
    #[test]
    fn aux_list() {
        let mut cfg = json!({"auxiliary":[{"api_key":"old"}]});
        let before = cfg.clone();
        assert!(reconcile_mirrors(&mut cfg, "old", None).is_empty());
        assert_eq!(cfg, before)
    }
    #[test]
    fn invalid_custom() {
        let mut cfg = json!({"custom_providers":[true,null,[]]});
        let before = cfg.clone();
        assert!(reconcile_mirrors(&mut cfg, "old", None).is_empty());
        assert_eq!(cfg, before)
    }
    #[test]
    fn bare() {
        let mut cfg = json!(null);
        let before = cfg.clone();
        assert!(reconcile_mirrors(&mut cfg, "old", None).is_empty());
        assert_eq!(cfg, before)
    }
    #[test]
    fn env_name() {
        let mut cfg = json!({"model":{"key_env":"old"}});
        let before = cfg.clone();
        assert!(reconcile_mirrors(&mut cfg, "old", None).is_empty());
        assert_eq!(cfg, before)
    }
    #[test]
    fn empty() {
        let mut cfg = json!({"model":{"api_key":""}});
        assert!(reconcile_mirrors(&mut cfg, "", None).is_empty())
    }
    #[test]
    fn same() {
        let mut cfg = json!({"model":{"api_key":"old"}});
        assert!(reconcile_mirrors(&mut cfg, "old", Some("old")).is_empty())
    }
    #[test]
    fn reference() {
        let mut cfg = json!({"model":{"api_key":"${KEY}"}});
        assert!(reconcile_mirrors(&mut cfg, "${KEY}", None).is_empty())
    }
    #[test]
    fn two() {
        let mut cfg = json!({"model":{"api":"old","api_key":"old"}});
        assert_eq!(
            reconcile_mirrors(&mut cfg, "old", None),
            ["model.api_key", "model.api"]
        )
    }
}

mod deletion {
    use super::*;
    #[test]
    fn input() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert_eq!(before.variables[KEY], OLD)
    }
    #[test]
    fn manual() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert_eq!(after.pool["first"], json!([{"source":"manual"}]))
    }
    #[test]
    fn empty_provider() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert!(after.pool.get("second").is_none())
    }
    #[test]
    fn removed_cache() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert!(!after.model_cache.contains_key("first"))
    }
    #[test]
    fn retained_cache() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert_eq!(after.model_cache["other"], "other")
    }
    #[test]
    fn source() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert!(after
            .suppressed
            .contains(&("second".into(), format!("env:{KEY}"))))
    }
    #[test]
    fn catalog() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert!(after
            .suppressed
            .contains(&("third".into(), format!("env:{KEY}"))))
    }
    #[test]
    fn paths() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert_eq!(
            change.response["config_scrubbed"],
            json!(["model.api_key", "providers.first.api_key"])
        )
    }
    #[test]
    fn providers() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert_eq!(
            change.response["providers"],
            json!(["first", "second", "third"])
        )
    }
    #[test]
    fn pruned() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert_eq!(change.response["pool_pruned"], json!(["first", "second"]))
    }
    #[test]
    fn private() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert!(!change.response.to_string().contains(OLD))
    }
    #[test]
    fn preserve() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert_eq!(after.config["providers"]["first"]["api"], "url")
    }
    #[test]
    fn model() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert_eq!(after.config["model"], json!({"name":"demo"}))
    }
    #[test]
    fn missing() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        assert_eq!(after.prepare(KEY, None, &[]).err(), Some(404))
    }
    #[test]
    fn again() {
        let before = fixture();
        let change = remove(&before);
        let after = &change.next;
        assert!(!after.variables.contains_key(KEY));
        let added = after.prepare(KEY, Some(NEW), &[]).unwrap();
        assert!(added.next.suppressed.is_empty())
    }
}

mod changes {
    use super::*;
    #[test]
    fn empty() {
        let s = fixture();
        assert_eq!(s.prepare(KEY, Some(""), &[]).err(), Some(400));
        assert_eq!(s.variables[KEY], OLD)
    }
    #[test]
    fn blank() {
        let s = fixture();
        assert_eq!(s.prepare(KEY, Some("  "), &[]).err(), Some(400));
        assert_eq!(s.variables[KEY], OLD)
    }
    #[test]
    fn preview() {
        let s = fixture();
        assert_eq!(s.prepare(KEY, Some("abcd...1234"), &[]).err(), Some(400));
        assert_eq!(s.variables[KEY], OLD)
    }
    #[test]
    fn display() {
        let s = fixture();
        assert_eq!(s.prepare(KEY, Some("«redacted:***»"), &[]).err(), Some(400));
        assert_eq!(s.variables[KEY], OLD)
    }
    #[test]
    fn stars() {
        let s = fixture();
        assert_eq!(s.prepare(KEY, Some("***"), &[]).err(), Some(400));
        assert_eq!(s.variables[KEY], OLD)
    }
    #[test]
    fn newline() {
        let s = fixture();
        assert_eq!(s.prepare(KEY, Some("abc\ndef"), &[]).err(), Some(400));
        assert_eq!(s.variables[KEY], OLD)
    }
    #[test]
    fn control() {
        let s = fixture();
        assert_eq!(s.prepare(KEY, Some("abc\tdef"), &[]).err(), Some(400));
        assert_eq!(s.variables[KEY], OLD)
    }
    #[test]
    fn rotate() {
        let c = fixture().prepare(KEY, Some(NEW), &[]).unwrap();
        assert_eq!(c.next.variables[KEY], NEW);
        assert_eq!(c.next.config["model"]["api_key"], NEW);
        assert_eq!(c.next.config["providers"]["first"]["api_key"], NEW);
        assert_eq!(c.response["config_updates"].as_array().unwrap().len(), 2)
    }
    #[test]
    fn pool() {
        let c = fixture().prepare(KEY, Some(NEW), &[]).unwrap();
        assert!(c.next.pool.get("second").is_none());
        assert!(c.refresh.contains("first"))
    }
    #[test]
    fn unchanged() {
        let s = fixture();
        let c = s.prepare(KEY, Some(OLD), &[]).unwrap();
        assert_eq!(s.pool, c.next.pool);
        assert_eq!(c.response["config_updates"], json!([]))
    }
    #[test]
    fn not_found() {
        assert_eq!(
            Credentials::default().prepare(KEY, None, &[]).err(),
            Some(404)
        )
    }
    #[test]
    fn pool_only() {
        let mut s = fixture();
        s.variables.clear();
        let c = remove(&s);
        assert_eq!(c.response["removed"], false);
        assert_eq!(c.response["found"], true);
        assert_eq!(c.next.config, s.config)
    }
    #[test]
    fn bad_config() {
        let mut s = fixture();
        s.config = Value::Null;
        assert_eq!(s.prepare(KEY, None, &[]).err(), Some(503))
    }
    #[test]
    fn bad_pool() {
        let mut s = fixture();
        s.pool = json!([]);
        assert_eq!(s.prepare(KEY, Some(NEW), &[]).err(), Some(503))
    }
    #[test]
    fn invalid() {
        assert_eq!(fixture().prepare("PATH", None, &[]).err(), Some(400))
    }
    #[test]
    fn oauth() {
        let mut pool = json!({"a":[{"source":"oauth"}]});
        let prev = pool.clone();
        assert!(prune_env_entries(&mut pool, KEY).is_empty());
        assert_eq!(pool, prev)
    }
    #[test]
    fn manual() {
        let mut pool = json!({"a":[{"source":"manual"}]});
        let prev = pool.clone();
        assert!(prune_env_entries(&mut pool, KEY).is_empty());
        assert_eq!(pool, prev)
    }
    #[test]
    fn device() {
        let mut pool = json!({"a":[{"source":"device_code"}]});
        let prev = pool.clone();
        assert!(prune_env_entries(&mut pool, KEY).is_empty());
        assert_eq!(pool, prev)
    }
    #[test]
    fn alias() {
        let mut pool = json!({"a":[{"source":"env:DEMO_API_KEY_2"}]});
        let prev = pool.clone();
        assert!(prune_env_entries(&mut pool, KEY).is_empty());
        assert_eq!(pool, prev)
    }
    #[test]
    fn case() {
        let mut pool = json!({"a":[{"source":"env:demo_api_key"}]});
        let prev = pool.clone();
        assert!(prune_env_entries(&mut pool, KEY).is_empty());
        assert_eq!(pool, prev)
    }
    #[test]
    fn other() {
        let mut pool = json!({"a":[{"source":"env:OTHER_API_KEY"}]});
        let prev = pool.clone();
        assert!(prune_env_entries(&mut pool, KEY).is_empty());
        assert_eq!(pool, prev)
    }
    #[test]
    fn multiple() {
        let mut pool = json!({"a":[{"source":"env:KEY"},{"source":"env:KEY"},null],"b":[]});
        assert_eq!(prune_env_entries(&mut pool, "KEY").len(), 1);
        assert_eq!(pool, json!({"a":[null],"b":[]}))
    }
}
