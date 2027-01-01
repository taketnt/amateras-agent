use amateras_agent::hermes_cli::{
    config::{config_command, lookup, split_key_path},
    config_backend::{
        parse, parse_value, read_config_doc, read_versioned, update_config, ExpectedVersion,
        MAX_CONFIG_BYTES,
    },
    config_backups::{list_config_backups, DEFAULT_KEEP},
    config_defaults::default_config,
    config_store::{ConfigPatch, ConfigStore},
    config_value_checks::validate_config_structure,
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

struct Profile(PathBuf);
impl Profile {
    fn new(text: &str) -> Self {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tmp")
            .join(format!(
                "settings-{}-{}",
                std::process::id(),
                SERIAL.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(dir.parent().unwrap()).unwrap();
        fs::create_dir(&dir).unwrap();
        if !text.is_empty() {
            fs::write(dir.join("config.yaml"), text).unwrap()
        }
        Self(dir)
    }
    fn file(&self) -> PathBuf {
        self.0.join("config.yaml")
    }
    fn raw(&self) -> String {
        fs::read_to_string(self.file()).unwrap()
    }
    fn doc(&self) -> Value {
        read_config_doc(&self.0).unwrap()
    }
    fn run(&self, args: &[&str]) -> Result<String, String> {
        config_command(&self.0, &[&["config"][..], args].concat())
    }
    fn cli(&self, args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_amateras"))
            .env_clear()
            .env("AMATERAS_HOME", &self.0)
            .arg("config")
            .args(args)
            .output()
            .unwrap()
    }
}
impl Drop for Profile {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}

#[test]
fn scalar_resolution() {
    for (text, expected) in [
        ("", Value::Null),
        ("~", Value::Null),
        ("null", Value::Null),
        ("YES", json!(true)),
        ("off", json!(false)),
        ("True", json!(true)),
        ("NO", json!(false)),
        ("0x20", json!(32)),
        ("-0b11", json!(-3)),
        ("+0o17", json!(15)),
        ("1_000", json!(1000)),
        ("-9223372036854775808", json!(i64::MIN)),
        ("18446744073709551615", json!(u64::MAX)),
        ("1.5e-3", json!(0.0015)),
        ("!!str 23", json!("23")),
        ("!!bool 'true'", json!(true)),
        ("!!int '12'", json!(12)),
        ("!!float 3", json!(3.0)),
        ("!!null ~", json!(null)),
        ("'it''s'", json!("it's")),
        ("2026-12-31", json!("2026-12-31")),
        ("'null'", json!("null")),
        ("\"\\u65e5\"", json!("日")),
        (
            "https://example.invalid/a#b",
            json!("https://example.invalid/a#b"),
        ),
        ("1.2.3", json!("1.2.3")),
        ("a:b", json!("a:b")),
    ] {
        assert_eq!(parse_value(text).unwrap(), expected, "{text:?}")
    }
}
#[test]
fn mappings_blocks_sequences_and_aliases() {
    let v=parse("\u{feff}---\n# comment\nbase: &base {one: 1, two: 2}\nother: &more {two: 8, three: 3}\nresult:\n  one: 0\n  <<: [*base, *more]\n  three: 4\nrows:\n- *base\n- name: '日本語'\n  tags: [alpha, beta]\ntext: |-\n  line 1\n  line 2\nsummary: >\n  a\n  b\n'<<': literal\n...\n").unwrap();
    assert_eq!(v["result"], json!({"one":0,"two":2,"three":4}));
    assert_eq!(v["rows"][0], v["base"]);
    assert_eq!(
        v["rows"][1],
        json!({"name":"日本語","tags":["alpha","beta"]})
    );
    assert_eq!(v["text"], "line 1\nline 2");
    assert_eq!(v["summary"], "a b\n");
    assert_eq!(v["<<"], "literal");
    assert_eq!(parse("# comment").unwrap(), json!({}));
    assert_eq!(
        parse("on: off\n123: yes").unwrap(),
        json!({"on":false,"123":true})
    );
}
#[test]
fn invalid_documents_never_include_values_in_errors() {
    for raw in [
        "[]",
        "string",
        "true",
        "a: 1\na: 2",
        "{x: 1, 'x': 2}",
        "a: [",
        "a: .nan",
        "b: +.Inf",
        "x: 18446744073709551616",
        "x: -9223372036854775809",
        "a: !!int nope",
        "a: !exec private_value",
        "a: !<tag:example.org,2024:test> private_value",
        "x: *absent",
        "x: &x [*x]",
        "x: {<<: 3}",
        "x: 1\n---\ny: 2",
        "? [a,b]\n: x",
        "a: a\0b",
        "'': private_value",
    ] {
        let err = parse(raw).expect_err(raw);
        assert!(!err.contains("private_value"))
    }
}
#[test]
fn resource_limits_apply_to_references_and_source() {
    let mut raw = "a0: &a0 [1,2,3,4]\n".to_owned();
    for i in 1..14 {
        let j = i - 1;
        raw.push_str(&format!("a{i}: &a{i} [*a{j},*a{j},*a{j},*a{j}]\n"))
    }
    assert!(parse(&raw).is_err());
    assert!(parse(&format!("x: {}0{}", "[".repeat(120), "]".repeat(120))).is_err());
    let p = Profile::new("");
    fs::File::create(p.file())
        .unwrap()
        .set_len(MAX_CONFIG_BYTES as u64 + 1)
        .unwrap();
    assert!(read_versioned(&p.0).is_err());
    assert!(read_config_doc(&p.0).is_err());
}
#[test]
fn byte_preservation_for_scalar_changes() {
    for (text, expected) in [
        (
            "# before\nagent:\n  gateway_timeout: 10 # local\n",
            "# before\nagent:\n  gateway_timeout: 45 # local\n",
        ),
        (
            "\u{feff}# 日本語\r\nagent: {gateway_timeout: 10, other: 'ok'}\r\n",
            "\u{feff}# 日本語\r\nagent: {gateway_timeout: 45, other: 'ok'}\r\n",
        ),
        (
            "agent: {gateway_timeout: 10}",
            "agent: {gateway_timeout: 45}",
        ),
    ] {
        let p = Profile::new(text);
        let result = p.run(&["set", "agent.gateway_timeout", "45"]).unwrap();
        assert_eq!(p.raw(), expected, "{result}");
        assert_eq!(
            fs::read_to_string(&list_config_backups(&p.file(), Some("good"))[0]).unwrap(),
            text
        );
    }
}
#[test]
fn inherited_edits_never_change_the_original() {
    let text = "original: &base {a: 1, b: [3,4]}\nderived: *base\nother: {<<: *base}\n";
    let p = Profile::new(text);
    let receipt = ConfigStore::for_home(&p.0)
        .set_key("derived.b.1", json!("yes"), ExpectedVersion::Any, &[])
        .unwrap();
    assert!(receipt.normalized);
    assert_eq!(p.doc()["original"], p.doc()["other"]);
    assert_eq!(p.doc()["derived"]["b"], json!([3, "yes"]));
    assert_eq!(fs::read_to_string(receipt.backup.unwrap()).unwrap(), text);
}
#[test]
fn compare_and_swap_missing_changed_and_noop() {
    let p = Profile::new("");
    let mut store = ConfigStore::for_home(&p.0);
    let missing = store.cas_version().unwrap();
    assert_eq!(missing, ExpectedVersion::Missing);
    let first = store.set_key("a.b", json!(42), missing, &[]).unwrap();
    assert!(first.changed && first.backup.is_none());
    assert_eq!(store.cas_version().unwrap(), first.version);
    assert!(store.unset_key("a.b", missing, &[]).is_err());
    assert!(
        !store
            .set_key("a.b", json!(42), first.version, &[])
            .unwrap()
            .changed
    );
    fs::write(p.file(), p.raw().replace("42", "43")).unwrap();
    assert!(store.unset_key("a.b", first.version, &[]).is_err());
    assert_eq!(p.doc(), json!({"a":{"b":43}}));
    assert!(list_config_backups(&p.file(), None).is_empty());
}
#[test]
fn atomic_failure_and_rotation() {
    let p = Profile::new("before: yes\n");
    let err = update_config(&p.0, ExpectedVersion::Any, |doc| {
        doc["before"] = json!(false);
        Err("abort".into())
    });
    assert!(err.is_err());
    assert_eq!(p.raw(), "before: yes\n");
    for i in 0..10 {
        let before = p.raw();
        let receipt = ConfigStore::for_home(&p.0)
            .set_key("number", json!(i), ExpectedVersion::Any, &[])
            .unwrap();
        assert_eq!(fs::read_to_string(receipt.backup.unwrap()).unwrap(), before);
    }
    let backups = list_config_backups(&p.file(), Some("good"));
    assert_eq!(backups.len(), DEFAULT_KEEP);
    assert_eq!(
        parse(&fs::read_to_string(&backups[0]).unwrap()).unwrap()["number"],
        8
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for path in backups.into_iter().chain([p.file()]) {
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            )
        }
    }
}
#[cfg(unix)]
#[test]
fn symlinks_fail_closed() {
    use std::os::unix::fs::symlink;
    let p = Profile::new("a: 1\n");
    let q = Profile::new("");
    symlink(p.file(), q.file()).unwrap();
    assert!(q.run(&["set", "model", "demo"]).is_err());
    assert!(read_config_doc(&q.0).is_err());
    symlink(&q.0, p.0.join("backups")).unwrap();
    assert!(p.run(&["set", "model", "demo"]).is_err());
    assert_eq!(p.raw(), "a: 1\n");
    assert!(!q.0.join("config").exists());
}

#[test]
fn patch_resolves_indexes_once() {
    let doc = json!({"items":(0..15).map(|n|json!({"n":n})).collect::<Vec<_>>(),"keep":true});
    let patch = ConfigPatch {
        set: [("items.11.n".to_string(), json!("changed"))].into(),
        unset: ["items.2", "items.10", "items.0"]
            .map(str::to_string)
            .into(),
    };
    let result = patch.apply(&doc, &[]).unwrap();
    assert_eq!(result["items"][8]["n"], "changed");
    assert_eq!(result["items"][1]["n"], 3);
    assert_eq!(result["items"][9]["n"], 12);
    assert_eq!(result["keep"], true);
    assert!(patch.apply(&doc, &["items.12.n"]).is_err());
    assert_eq!(doc["items"].as_array().unwrap().len(), 15)
}
#[test]
fn conflicting_targets_are_atomic() {
    let doc = json!({"items":[{"a":1}],"a.b":{"c":2},"extra":false});
    for (one, two) in [
        ("items", "items.0.a"),
        ("items.0", "items.00"),
        (r"a\.b.c", "a.b.c"),
        ("a.b", "a.b.c"),
        ("extra", "extra"),
    ] {
        let patch = ConfigPatch {
            set: [(one.into(), json!(false))].into(),
            unset: vec![two.into()],
        };
        assert!(patch.apply(&doc, &[]).is_err(), "{one} and {two}")
    }
    for key in [
        "",
        "a..b",
        "a.\n",
        " tail",
        "a. b",
        "items.4",
        "items.-1",
        "items.x",
        "extra.child",
    ] {
        let patch = ConfigPatch {
            set: [(key.into(), json!(false))].into(),
            ..Default::default()
        };
        assert!(patch.apply(&doc, &[]).is_err(), "{key:?}")
    }
    let p = Profile::new(&doc.to_string());
    let patch = ConfigPatch {
        set: [("extra".into(), json!(true))].into(),
        unset: vec!["missing".into()],
    };
    assert!(ConfigStore::for_home(&p.0)
        .patch_keys(&patch, ExpectedVersion::Any, &[])
        .is_err());
    assert_eq!(p.doc(), doc);
    assert!(list_config_backups(&p.file(), None).is_empty());
}
#[test]
fn locked_paths_cover_ancestors_and_literal_dots() {
    let doc = json!({"model":{"aliases":{"a.b":[1,2]}}});
    for target in [
        "model",
        "model.aliases",
        r"model.aliases.a\.b",
        "model.aliases.a.b.01",
        "model.aliases.a.b.0",
    ] {
        let patch = ConfigPatch {
            unset: vec![target.into()],
            ..Default::default()
        };
        assert!(
            patch.apply(&doc, &["model.aliases.a.b.1"]).is_err(),
            "{target}"
        );
        assert_eq!(
            patch.apply(&doc, &["model.alias"]).is_ok(),
            target != "model",
            "{target}"
        )
    }
}
#[test]
fn cli_patch_dry_run_apply_and_rollback() {
    let p = Profile::new("agent:\n  gateway_timeout: 30\nskills:\n  disabled: [one, two, three]\n");
    let change="{set: {agent.gateway_timeout: 32, skills.disabled.1: updated}, unset: [skills.disabled.0]}";
    let original = p.raw();
    let preview = p.cli(&["patch", change]);
    assert!(preview.status.success(), "{:?}", preview.stderr);
    assert_eq!(p.raw(), original);
    let result = p.cli(&["patch", change, "--apply"]);
    assert!(result.status.success(), "{:?}", result.stderr);
    assert_eq!(
        p.doc(),
        json!({"agent":{"gateway_timeout":32},"skills":{"disabled":["updated","three"]}})
    );
    assert_eq!(list_config_backups(&p.file(), None).len(), 1);
    let updated = p.raw();
    for bad in [
        "{}",
        "{set: true}",
        "{unset: nope}",
        "{unset: [1]}",
        "{change: {a: 1}}",
        "{set: {model: new}, unset: [missing]}",
        "{set: {model: new, model.default: old}}",
        "{set: {approvals.mode: off}}",
        "{unset: [command_allowlist]}",
        "{set: {agent.gateway_timeout: []}}",
    ] {
        assert!(
            p.run(&["patch", bad, "--apply", "--force"]).is_err(),
            "{bad}"
        );
        assert_eq!(p.raw(), updated)
    }
}
#[test]
fn cli_raw_merged_and_typed_edits() {
    let p = Profile::new("model: {default: old, provider: custom}\n");
    assert!(p.run(&["get", "agent.gateway_timeout", "--raw"]).is_err());
    assert_eq!(p.run(&["get", "agent.gateway_timeout"]).unwrap(), "1800");
    p.run(&["set", "model", "yes"]).unwrap();
    assert_eq!(
        p.doc()["model"],
        json!({"default":"yes","provider":"custom"})
    );
    p.run(&["set", "skills.disabled", "[alpha, beta]"]).unwrap();
    p.run(&["unset", "skills.disabled.0"]).unwrap();
    assert_eq!(
        p.run(&["get", "skills.disabled", "--json"]).unwrap(),
        "[\"beta\"]"
    );
    p.run(&["set", "model.aliases", "{test: sample}"]).unwrap();
    assert_eq!(p.doc()["model"]["aliases"]["test"], "sample");
    let err = p.run(&["set", "agent.gateway_timout", "32"]).unwrap_err();
    assert!(err.contains("gateway_timeout"), "{err}");
    p.run(&["set", "--force", "site.color", "blue"]).unwrap();
    assert_eq!(p.doc()["site"]["color"], "blue");
    let previous = p.raw();
    for (key, value) in [
        ("agent.gateway_timeout", "3.5"),
        ("voice.submit_mode", "other"),
        ("model", "[bad]"),
        ("skills.disabled", "hello"),
        ("agent.gateway_timeout", "true"),
        ("skills.disabled", "[invalid"),
    ] {
        assert!(p.run(&["set", key, value]).is_err(), "{key}: {value}");
        assert_eq!(p.raw(), previous);
    }
}
#[test]
fn protected_fields_are_neither_echoed_nor_overwritten() {
    let p=Profile::new("model:\n  api_key: private_value\n  default: demo\n  provider: local\n  extra_headers: {Custom: private_value}\nproviders:\n  sample: {password: private_value}\n");
    let original = p.raw();
    for key in [
        "model",
        "model.api_key",
        "model.extra_headers.Custom",
        "providers",
        "providers.sample.password",
    ] {
        assert!(!p
            .run(&["get", key, "--raw", "--json"])
            .unwrap()
            .contains("private_value"));
        assert!(p.run(&["unset", key]).is_err())
    }
    for (key, value) in [
        ("model.provider", "remote"),
        ("model", "new"),
        ("model.base_url", "https://example.invalid"),
        ("extensions", "[{token: private_value}]"),
        ("agent._setting", "yes"),
        ("model.api_key", "private_value"),
        ("extensions", "{env: {entry: private_value}}"),
    ] {
        let err = p.run(&["set", key, value, "--force"]).unwrap_err();
        assert!(!err.contains("private_value"))
    }
    for cmd in ["show", "check", "migrate"] {
        assert!(!p.run(&[cmd]).unwrap().contains("private_value"))
    }
    assert_eq!(p.raw(), original);
}
#[test]
fn config_read_fails_closed_and_keeps_raw_references() {
    let p = Profile::new("model: '${LOCAL_MODEL}'\n");
    let call = |env: &str, value: &str, args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_amateras"))
            .env_clear()
            .env("AMATERAS_HOME", &p.0)
            .env("LOCAL_MODEL", "private_value")
            .env(env, value)
            .arg("config")
            .args(args)
            .output()
            .unwrap()
    };
    let raw = call("AMATERAS_CONFIG_BACKEND", "file", &["get", "model"]);
    assert!(raw.status.success());
    assert_eq!(
        String::from_utf8(raw.stdout).unwrap().trim(),
        "${LOCAL_MODEL}"
    );
    for (k, v) in [
        ("AMATERAS_IGNORE_USER_CONFIG", "1"),
        ("AMATERAS_CONFIG_BACKEND", "remote"),
    ] {
        assert!(!call(k, v, &["set", "model", "edited"]).status.success());
    }
    assert_eq!(p.doc()["model"], "${LOCAL_MODEL}");
    for malformed in ["x: [", "x: 2\nx: 3\n", "a: !external private_value", "[]"] {
        fs::write(p.file(), malformed).unwrap();
        for args in [
            &["migrate", "--apply"][..],
            &["set", "model", "x"],
            &["patch", "{set: {model: x}}", "--apply"],
        ] {
            let err = p.run(args).unwrap_err();
            assert!(!err.contains("private_value"));
            assert_eq!(p.raw(), malformed)
        }
    }
}
#[test]
fn diagnostics_check_shape_without_disclosing_contents() {
    let cfg=parse("custom_providers:\n  base_url: private_value\n  fallback_model: bad\nvoice: {auto_tts_mode: bad, submit_mode: other}\ntimezone: false\ntoolsets: '[one, two]'\napi_key: private_value\n").unwrap();
    let issues = validate_config_structure(&cfg, &default_config());
    for field in [
        "custom_providers",
        "fallback_model",
        "voice.auto_tts_mode",
        "voice.submit_mode",
        "timezone",
        "toolsets",
        "api_key",
    ] {
        assert!(
            issues.iter().any(|i| i.message.contains(field)),
            "{field}: {issues:?}"
        )
    }
    assert!(!format!("{issues:?}").contains("private_value"));
    for (cfg, errors, warnings) in [
        (json!({"fallback_model":false}), 1, 0),
        (json!({"fallback_model":["bad",{"provider":"a"}]}), 1, 1),
        (json!({"fallback_model":{}}), 0, 0),
        (json!({"custom_providers":[{},true],"model":"demo"}), 0, 3),
        (
            json!({"custom_providers":[{"name":"a","base_url":"local"}]}),
            0,
            1,
        ),
        (json!({"custom_providers":false}), 1, 0),
        (json!({"my_extension":12}), 0, 0),
    ] {
        let found = validate_config_structure(&cfg, &default_config());
        assert_eq!(
            found.iter().filter(|i| i.severity == "error").count(),
            errors,
            "{found:?}"
        );
        assert_eq!(
            found.iter().filter(|i| i.severity == "warning").count(),
            warnings,
            "{found:?}"
        )
    }
}

#[test]
fn migration_preview_apply_and_idempotence() {
    let original="_config_version: 57\nvoice:\n  gpt_live: {model: gpt-live-1}\nlsp: {enabled: true, install_strategy: auto}\ntts: {gemini: {model: gemini-2.5-flash-preview-tts}}\npaste_collapse_threshold: 5\npaste_collapse_threshold_fallback: 0\npaste_collapse_char_threshold: 2000\n";
    let p = Profile::new(original);
    let preview = p.run(&["migrate"]).unwrap();
    assert!(preview.contains("[58, 59, 60, 62, 63]"), "{preview}");
    assert_eq!(p.raw(), original);
    assert!(list_config_backups(&p.file(), None).is_empty());
    let result = p.cli(&["migrate", "--apply"]);
    assert!(result.status.success(), "{result:?}");
    let next = p.doc();
    assert_eq!(next["_config_version"], 63);
    assert_eq!(
        next["lsp"],
        json!({"enabled":false,"install_strategy":"manual"})
    );
    assert_eq!(next["voice"]["voice_chat_mode"], "chained");
    assert_eq!(next["voice"]["gpt_live"], json!({}));
    assert_eq!(next["tts"]["gemini"], json!({}));
    assert_eq!(next["paste_collapse_threshold"], 50);
    assert_eq!(next["paste_collapse_threshold_fallback"], 0);
    assert_eq!(next["paste_collapse_char_threshold"], 10000);
    assert_eq!(p.run(&["migrate", "--apply"]).unwrap(), "No changes");
    let backups = list_config_backups(&p.file(), None);
    assert_eq!(backups.len(), 1);
    assert_eq!(fs::read_to_string(&backups[0]).unwrap(), original)
}
#[test]
fn migration_does_not_publish_partial_results() {
    for raw in [
        "_config_version: 11",
        "_config_version: 64",
        "_config_version: 62.5",
        "_config_version: 51\nbrowser: {backend: off}",
        "gateway: {multiplex_profile_allowlist: []}",
        "compression: {summary_model: foo}\nauxiliary: 3",
        "_config_version: 44\nplatform_toolsets: {cli: [web]}",
    ] {
        let p = Profile::new(raw);
        assert!(p.run(&["migrate", "--apply"]).is_err(), "{raw}");
        assert_eq!(p.raw(), raw);
        assert!(list_config_backups(&p.file(), None).is_empty())
    }
    let p = Profile::new("");
    assert!(p.run(&["migrate", "--apply"]).is_err());
    assert!(!p.file().exists());
}
#[test]
fn migration_legacy_values_and_explicit_overrides() {
    let p=Profile::new("compression: {summary_model: old, summary_provider: custom, summary_base_url: local}\nauxiliary: {compression: {model: pinned, provider: auto}}\nplugins: {enabled: [demo, nemo_relay, observability/nemo_relay]}\nmcp_servers: {sample: {disabled: yes}}\n");
    p.run(&["migrate", "--apply"]).unwrap();
    let v = p.doc();
    assert_eq!(v["compression"], json!({}));
    assert_eq!(
        v["auxiliary"]["compression"],
        json!({"model":"pinned","provider":"custom","base_url":"local"})
    );
    assert_eq!(v["plugins"]["enabled"], json!(["demo"]));
    assert_eq!(v["mcp_servers"]["sample"], json!({"enabled":false}));
}
#[test]
fn migration_retires_only_matching_slots_and_images() {
    let original = json!({"_config_version":47,"terminal":{
        "docker_image":"nikolaik/python-nodejs:python3.11-nodejs20","custom_setting":"mine"},
        "moa":{"reference_models":{"provider":"openai-codex","model":"gpt-5.5"},"presets":{
            "one":{"reference_models":[{"provider":"openai","model":"gpt-5.5"},{"provider":"chatgpt","model":"gpt-5.5"}]},
            "two":{"reference_models":"[{\"provider\":\"openai-codex\",\"model\":\"gpt-5.5\"}]"},
            "three":{"reference_models":"invalid"}}}});
    let p = Profile::new(&original.to_string());
    p.run(&["migrate", "--apply"]).unwrap();
    let v = p.doc();
    assert_eq!(v["terminal"], json!({"custom_setting":"mine"}));
    assert_eq!(v["moa"]["reference_models"][0]["model"], "gpt-6.1-sol");
    let presets = &v["moa"]["presets"];
    assert_eq!(presets["one"]["reference_models"][0]["model"], "gpt-5.5");
    assert_eq!(
        presets["one"]["reference_models"][1]["model"],
        "gpt-6.1-sol"
    );
    assert_eq!(
        presets["two"]["reference_models"][0]["model"],
        "gpt-6.1-sol"
    );
    assert_eq!(presets["three"]["reference_models"], "invalid")
}
#[test]
fn worker_rebase_preserves_newer_settings_and_references() {
    use amateras_agent::hermes_cli::config_worker_save::FrozenWorker;
    let p=Profile::new("model: '${LOCAL_MODEL}'\nagent: {gateway_timeout: 12, other: updated}\nlist: [extra, keep]\n");
    let snapshot = json!({"model":"${LOCAL_MODEL}","agent":{"gateway_timeout":12,"other":"old"},"list":["keep","removed"]});
    let mut loaded = snapshot.clone();
    loaded["model"] = json!("demo");
    let mut desired = loaded.clone();
    desired["agent"]["gateway_timeout"] = json!(20);
    desired["list"] = json!(["keep", "removed", "add"]);
    let worker = || FrozenWorker {
        loaded: &loaded,
        snapshot: &snapshot,
        bypass_defaults: None,
    };
    let mut store = ConfigStore::for_home(&p.0);
    assert!(store
        .save_worker(&desired, worker(), None, &["agent"])
        .is_err());
    store
        .save_worker(&desired, worker(), None, &["model"])
        .unwrap();
    assert_eq!(
        p.doc(),
        json!({"model":"${LOCAL_MODEL}","agent":{"gateway_timeout":20,"other":"updated"},"list":["extra","keep","add"]})
    )
}
#[test]
fn layers_invalidate_environment_and_do_not_persist_overlays() {
    use amateras_agent::hermes_cli::{
        config_env_refs::{EnvRefs, Environment},
        config_store::{ConfigLayer, OnReadError},
    };
    let p = Profile::new("model: '${LOCAL_MODEL}'\nagent: {gateway_timeout: 12}\n");
    let mut store = ConfigStore::for_home(&p.0);
    let overlay = json!({"model":{"provider":"custom"},"agent":{"gateway_timeout":80}});
    for name in ["a", "b", "c"] {
        let vars = Environment::from([("LOCAL_MODEL".into(), name.into())]);
        let env = EnvRefs::refs_read_from(&vars);
        for layer in [
            ConfigLayer::Raw,
            ConfigLayer::Effective,
            ConfigLayer::Merged,
        ] {
            let v = store
                .read_local_layer(layer, OnReadError::Raise, Some(&overlay), &env)
                .unwrap()
                .value;
            if layer == ConfigLayer::Raw {
                assert_eq!(v["agent"]["gateway_timeout"], 12);
                assert_eq!(v["model"], "${LOCAL_MODEL}");
            } else {
                assert_eq!(v["agent"]["gateway_timeout"], 80);
                assert_eq!(v["model"], json!({"provider":"custom","default":name}));
                assert_eq!(v.get("toolsets").is_some(), layer == ConfigLayer::Merged)
            }
        }
    }
    assert_eq!(p.doc()["model"], "${LOCAL_MODEL}")
}

/// Exercise every leaf, including empty maps and lists, without one process or
/// disk write per key. The ordinary document walk is independent of key lookup.
#[test]
fn all_default_paths_round_trip_in_one_transaction() {
    fn collect(prefix: &str, node: &Value, leaves: &mut Vec<(String, Value)>) {
        if let Some(fields) = node.as_object().filter(|o| !o.is_empty()) {
            for (k, v) in fields {
                let escaped = k.replace('.', r"\.");
                let name = if prefix.is_empty() {
                    escaped
                } else {
                    format!("{prefix}.{escaped}")
                };
                collect(&name, v, leaves)
            }
        } else if let Some(items) = node.as_array().filter(|a| !a.is_empty()) {
            for (i, v) in items.iter().enumerate() {
                collect(&format!("{prefix}.{i}"), v, leaves)
            }
        } else {
            leaves.push((prefix.to_owned(), node.clone()))
        }
    }
    let defaults = default_config();
    let mut leaves = Vec::new();
    collect("", &defaults, &mut leaves);
    let original = defaults.to_string();
    let parsed = parse(&original).unwrap();
    assert_eq!(parsed, defaults);
    let mut sets = ConfigPatch::default();
    let mut undo = ConfigPatch::default();
    for (i, (key, expected)) in leaves.iter().enumerate() {
        let parts = split_key_path(key).unwrap();
        assert_eq!(lookup(&parsed, &parts), Some(expected), "{key}");
        let unique = json!(format!("変更-{i}"));
        sets.set.insert(key.clone(), unique);
        undo.set.insert(key.clone(), expected.clone());
        let one = ConfigPatch {
            unset: vec![key.clone()],
            ..Default::default()
        };
        assert!(one.apply(&parsed, &[key]).is_err(), "{key}");
        let deleted = one.apply(&parsed, &[]).unwrap();
        if let Some(items) = lookup(&parsed, &parts[..parts.len() - 1]).and_then(Value::as_array) {
            assert_eq!(
                lookup(&deleted, &parts[..parts.len() - 1])
                    .unwrap()
                    .as_array()
                    .unwrap()
                    .len()
                    + 1,
                items.len(),
                "{key}"
            )
        } else {
            assert_eq!(lookup(&deleted, &parts), None, "{key}")
        }
    }
    let p = Profile::new(&format!("# local profile\n{original}\n"));
    let mut store = ConfigStore::for_home(&p.0);
    let receipt = store.patch_keys(&sets, ExpectedVersion::Any, &[]).unwrap();
    let edited = p.doc();
    for (key, expected) in &sets.set {
        assert_eq!(
            lookup(&edited, &split_key_path(key).unwrap()),
            Some(expected),
            "{key}"
        )
    }
    store.patch_keys(&undo, receipt.version, &[]).unwrap();
    assert_eq!(p.doc(), defaults);
    assert!(leaves.len() > 500);
    println!("{} default paths checked", leaves.len())
}

#[test]
fn aliases_and_envelopes_are_masked_before_selection_and_export() {
    use amateras_agent::hermes_cli::profiles_export_scrub::scrub_export_secrets;
    let raw="model: {api_key: &key private_marker}\ncopy: *key\nsettings: [{encoding: plain, value: another_marker}]\nname: sample # private_comment\n";
    let p = Profile::new(raw);
    for k in ["model.api_key", "copy", "settings.0.value"] {
        assert_eq!(p.run(&["get", k, "--raw"]).unwrap(), "***", "{k}");
    }
    assert!(p
        .run(&["set", "--force", "settings.0.value", "test"])
        .is_err());
    assert_eq!(p.raw(), raw);
    fs::write(p.0.join("config.yaml.good.1"), raw).unwrap();
    scrub_export_secrets(&p.0, |s, force| {
        assert!(force);
        assert!(!s.contains("marker") && !s.contains("private_comment"));
        Ok(s.to_owned())
    })
    .unwrap();
    assert_eq!(p.doc()["copy"], "***");
    assert_eq!(p.doc()["name"], "sample");
    assert_eq!(p.doc()["settings"][0]["value"], "***");
    fs::write(p.file(), "api_key: [").unwrap();
    assert!(scrub_export_secrets(&p.0, |s, _| Ok(s.into())).is_err())
}
#[test]
fn skin_and_skill_commands_share_the_profile() {
    let p = Profile::new(
        "base: &base {disabled: [local]}\nskills: {<<: *base}\ndisplay: {skin: default}\n# keep\n",
    );
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_amateras"))
            .env_clear()
            .env("AMATERAS_HOME", &p.0)
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    run(&["skin", "use", "mono"]);
    assert!(p.raw().contains("# keep"));
    assert_eq!(p.doc()["display"]["skin"], "mono");
    assert!(run(&["skills", "config"]).contains("local"));
    assert_eq!(p.doc()["skills"]["disabled"], json!(["local"]));
    assert!(run(&["skin", "list"]).contains("* mono"))
}
#[test]
fn writer_lock_excludes_another_editor() {
    use amateras_agent::hermes_cli::runtime_state::config_write_locks;
    let p = Profile::new("model: old\n");
    let guard = config_write_locks(&[&p.file()]).unwrap();
    assert!(p.run(&["set", "model", "new"]).is_err());
    assert_eq!(p.raw(), "model: old\n");
    drop(guard);
    p.run(&["set", "model", "new"]).unwrap();
    assert_eq!(p.doc()["model"], "new");
}
#[test]
fn conflict_after_preview_does_not_replace_a_newer_file() {
    let p = Profile::new("model: old\n");
    let (_, version) = read_versioned(&p.0).unwrap();
    let mut called = false;
    fs::write(p.file(), "model: new\n").unwrap();
    assert!(update_config(&p.0, version, |_| {
        called = true;
        Ok(())
    })
    .is_err());
    assert!(!called);
    assert_eq!(p.raw(), "model: new\n");
    assert!(list_config_backups(&p.file(), None).is_empty());
}
#[test]
fn write_failure_refuses_to_fall_back_to_unprotected_output() {
    let p = Profile::new("x: true\n");
    fs::write(p.0.join("backups"), "occupied").unwrap();
    assert!(p.run(&["set", "model", "demo"]).is_err());
    assert_eq!(p.raw(), "x: true\n");
    assert_eq!(fs::read_to_string(p.0.join("backups")).unwrap(), "occupied")
}

#[test]
fn model_string_promotion_and_nested_type_checks() {
    let p = Profile::new("model: '001'\nother: keep\n");
    p.run(&["set", "model.provider", "custom"]).unwrap();
    assert_eq!(
        p.doc(),
        json!({"model":{"provider":"custom","default":"001"},"other":"keep"})
    );
    p.run(&["set", "model", "002"]).unwrap();
    assert_eq!(
        p.doc()["model"],
        json!({"provider":"custom","default":"002"})
    );
    let original = p.raw();
    for (key, value) in [
        ("agent", "{gateway_timeout: [2]}"),
        ("model", "{provider: true}"),
        ("model", "{default: [other]}"),
        ("agent", "{agent_cache: {max_size: none}}"),
    ] {
        assert!(p.run(&["set", "--force", key, value]).is_err(), "{key}");
        assert_eq!(p.raw(), original)
    }
    let p = Profile::new("model: first\n");
    p.run(&[
        "patch",
        "{set: {model.provider: custom, model.base_url: local}}",
        "--apply",
    ])
    .unwrap();
    assert_eq!(
        p.doc()["model"],
        json!({"default":"first","provider":"custom","base_url":"local"})
    )
}

fn remove_paths(paths: &[&str]) -> ConfigPatch {
    ConfigPatch {
        unset: paths.iter().map(|s| (*s).into()).collect(),
        ..Default::default()
    }
}
#[test]
fn list_prune_only_empty_mappings() {
    let doc = json!({"items":[{"a":{"b":1}},{"a":2,"keep":[]},{},{"x":[1]}]});
    let patch = remove_paths(&["items.0.a.b", "items.1.a", "items.3.x.0"]);
    assert_eq!(
        patch.apply(&doc, &[]).unwrap(),
        json!({"items":[{"keep":[]},{},{"x":[]}]})
    );
    let last = json!({"items":[{"a":1}]});
    assert_eq!(
        remove_paths(&["items.0.a"]).apply(&last, &[]).unwrap(),
        json!({"items":[]})
    );
}

#[test]
fn list_prune_preserves_replacements() {
    let doc = json!({"items":[{"z":1},{"old":2},{"last":3}]});
    let mut patch = remove_paths(&["items.0.z", "items.1.old"]);
    patch.set.insert("items.0.a".into(), json!({}));
    patch.set.insert("items.2.last".into(), json!(4));
    assert_eq!(
        patch.apply(&doc, &[]).unwrap(),
        json!({"items":[{"a":{}},{"last":4}]})
    );
    assert_eq!(doc["items"][2]["last"], 3);
}
#[test]
fn list_prune_nested_batches() {
    let doc = json!({"groups":[{"x":1},{"inner":[{"a":{"b":1}},{"a":{"b":2}},{"a":{"b":3}}]}]});
    let patch = remove_paths(&["groups.0.x", "groups.1.inner.0.a.b", "groups.1.inner.2.a.b"]);
    assert_eq!(
        patch.apply(&doc, &[]).unwrap(),
        json!({"groups":[{"inner":[{"a":{"b":2}}]}]})
    );
}

#[test]
fn list_locks_protect_implicit_shifts() {
    let doc = json!({"v.1":[{"k":1},{"k":2},{"k":3}]});
    let patch = remove_paths(&["v.1.0.k"]);
    assert!(patch.apply(&doc, &[r"v\.1.02.k"]).is_err());
    assert!(remove_paths(&["v.1.0.k"])
        .apply(&doc, &["v.1.00.k"])
        .is_err());
    assert_eq!(
        remove_paths(&["v.1.2.k"])
            .apply(&doc, &["v.1.0.k"])
            .unwrap()["v.1"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(doc["v.1"][0]["k"], 1);
}

#[test]
fn list_locks_preserve_numeric_mapping_names() {
    let doc = json!({"items":{"01":{"v":1},"1":{"v":2}}});
    assert_eq!(
        remove_paths(&["items.1.v"])
            .apply(&doc, &["items.01.v"])
            .unwrap(),
        json!({"items":{"01":{"v":1}}})
    );
}
#[test]
fn list_locks_dotted_ambiguity_before_shift() {
    let doc = json!({"items":[{"first":true},{}]});
    let mut patch = remove_paths(&["items.0"]);
    patch.set.insert("items.1.a.b".into(), json!(1));
    patch.set.insert(r"items.1.a\.b.c".into(), json!(2));
    assert!(patch.apply(&doc, &[]).is_err());
    assert_eq!(doc["items"][1], json!({}));
}
#[test]
fn list_locks_no_partial_write() {
    let p = Profile::new("items:\n  - a: 1\n  - a: 2\n");
    let before = fs::read(p.file()).unwrap();
    let mut store = ConfigStore::for_home(&p.0);
    assert!(store
        .patch_keys(
            &remove_paths(&["items.0.a"]),
            ExpectedVersion::Any,
            &["items.1.a"]
        )
        .is_err());
    assert_eq!(fs::read(p.file()).unwrap(), before);
    assert!(list_config_backups(&p.file(), Some("good")).is_empty());
}

mod profile_save {
    use super::*;
    use amateras_agent::hermes_cli::{
        config::{
            canonicalize_config, explicit_config_paths, preserve_env_ref_templates,
            strip_default_values,
        },
        config_env_refs::{EnvRefs, Environment},
        config_store::merge_user_config,
        config_worker_save::FrozenWorker,
    };

    #[test]
    fn nested_turns_take_precedence_on_save() {
        let raw = json!({"max_turns":20,"agent":{"max_turns":null,"profile":"a"}});
        let saved = canonicalize_config(raw.clone());
        assert_eq!(saved, json!({"agent":{"max_turns":null,"profile":"a"}}));
        assert_eq!(canonicalize_config(saved.clone()), saved);
        assert_eq!(merge_user_config(&json!({}), raw)["agent"]["max_turns"], 20);
    }
    #[test]
    fn sparse_and_legacy_profiles() {
        assert_eq!(canonicalize_config(json!({})), json!({}));
        assert_eq!(
            canonicalize_config(json!({"agent":false})),
            json!({"agent":{}})
        );
        let saved = canonicalize_config(json!({"max_turns":0,"model":{"name":"demo"}}));
        assert_eq!(
            saved,
            json!({"agent":{"max_turns":0},"model":{"default":"demo"}})
        );
    }
    #[test]
    fn strip_only_implicit_defaults() {
        let defaults = json!({"agent":{"a":1,"b":false},"model":{"default":"demo"},"a.b":null,"_config_version":5,"list":[]});
        let raw = json!({"agent":"legacy","model":{"default":"demo"},"a.b":null});
        let keep = explicit_config_paths(&raw, &defaults);
        assert!(!keep.contains(&vec!["agent".into()]));
        assert_eq!(
            strip_default_values(&defaults, &defaults, &keep),
            json!({"model":{"default":"demo"},"a.b":null,"_config_version":5})
        );
        assert_eq!(
            strip_default_values(
                &json!({"list":[2],"x":null,"agent":{"a":1,"b":true}}),
                &defaults,
                &keep
            ),
            json!({"list":[2],"agent":{"b":true}})
        );
    }
    #[test]
    fn sparse_save_restores_before_stripping() {
        use amateras_agent::hermes_cli::config::{prepare_sparse_config, ConfigPaths};
        let raw = json!({"model":{"name":"${MODEL}"},"max_turns":10,"path.key":null});
        let loaded = json!({"model":{"default":"demo"},"agent":{"max_turns":10},"path.key":null,"keep":true,"extra":false});
        let vars = Environment::new();
        let keep = ConfigPaths::from([vec!["keep".into()]]);
        let out = prepare_sparse_config(
            loaded.clone(),
            &raw,
            &loaded,
            &loaded,
            &keep,
            &EnvRefs::refs_read_from(&vars),
        );
        assert_eq!(
            out,
            json!({"model":{"default":"${MODEL}"},"path.key":null,"keep":true})
        );
    }
    #[test]
    fn refs_survive_reorder_and_env_change() {
        let vars = Environment::from([("A".into(), "new".into())]);
        let env = EnvRefs::refs_read_from(&vars);
        let raw = json!([{"name":"a","v":"${A}"},{"name":"b","v":"prefix-${B}"}]);
        let loaded = json!([{"name":"a","v":"old"},{"name":"b","v":"prefix-value"}]);
        let mut edited =
            json!([{"name":"b","v":"prefix-value"},{"name":"a","v":"new"},{"name":"c","v":"old"}]);
        preserve_env_ref_templates(&mut edited, &raw, &loaded, &env);
        assert_eq!(edited, json!([raw[1],raw[0],{"name":"c","v":"old"}]));
    }
    #[test]
    fn refs_use_positions_for_duplicate_names() {
        let vars = Environment::new();
        let env = EnvRefs::refs_read_from(&vars);
        let raw = json!([{"name":"a","v":"${X}"},{"name":"a","v":"${Y}"}]);
        let loaded = json!([{"name":"a","v":"one"},{"name":"a","v":"two"}]);
        let mut edited = loaded.clone();
        edited[1]["v"] = json!("changed");
        preserve_env_ref_templates(&mut edited, &raw, &loaded, &env);
        assert_eq!(edited[0], raw[0]);
        assert_eq!(edited[1]["v"], "changed");
    }
    #[test]
    fn refs_worker_edit_does_not_persist_expansion() {
        let p = Profile::new("models:\n  - name: demo\n    url: '${SERVICE}'\n    limit: 1\n");
        let snapshot = p.doc();
        let mut loaded = snapshot.clone();
        loaded["models"][0]["url"] = json!("expanded-private-value");
        let mut edited = loaded.clone();
        edited["models"][0]["limit"] = json!(2);
        let worker = FrozenWorker {
            loaded: &loaded,
            snapshot: &snapshot,
            bypass_defaults: None,
        };
        ConfigStore::for_home(&p.0)
            .save_worker(&edited, worker, None, &[])
            .unwrap();
        let doc = p.doc();
        assert_eq!(
            doc,
            json!({"models":[{"name":"demo","url":"${SERVICE}","limit":2}]})
        );
    }
}

#[test]
fn profile_field_lookup_keeps_table_columns_separate() {
    use amateras_agent::persistence::sqlite::conversation::_store::compression::required_inputs::{
        Parent, Row,
    };
    let row = json!({"id":"child","parent_session_id":null,"created_source":"here"});
    assert_eq!(Row(&row).id().unwrap(), "child");
    assert_eq!(Parent(&row).parent_session_id(), Ok(&Value::Null));
    assert_eq!(Row(&row).created_source().unwrap(), "here");
    assert!(Row(&row).ended_at().is_err());
}
#[test]
fn profile_field_lookup_empty_schedule() {
    use amateras_agent::tools::cronjob_tools::required_inputs::{Job, Refreshed};
    let job = json!({"id":"j","next_run_at":null});
    assert_eq!(Job(&job).id().unwrap(), "j");
    assert_eq!(Refreshed(&job).next_run_at(), Ok(&Value::Null));
    assert!(Job(&job).name().is_err());
}
