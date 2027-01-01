use amateras_agent::hermes_cli::{
    web_routers::actions::*,
    web_server_memory::{discover_statuses, normalize_provider, ProviderInfo},
};
use serde_json::json;
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Seek, SeekFrom},
};
fn tail(input: &str, n: usize) -> Vec<String> {
    tail_lines(&mut Cursor::new(input.as_bytes()), n).unwrap()
}

mod lines {
    use super::*;
    #[test]
    fn zero() {
        assert_eq!(json!(tail("abc", 0)), json!([]))
    }
    #[test]
    fn empty() {
        assert_eq!(json!(tail("", 1)), json!([]))
    }
    #[test]
    fn single() {
        assert_eq!(json!(tail("one", 1)), json!(["one"]))
    }
    #[test]
    fn terminal() {
        assert_eq!(json!(tail("one\n", 1)), json!(["one"]))
    }
    #[test]
    fn last() {
        assert_eq!(json!(tail("1\n2\n3", 2)), json!(["2", "3"]))
    }
    #[test]
    fn final_line() {
        assert_eq!(json!(tail("a\nb\nc\n", 2)), json!(["b", "c"]))
    }
    #[test]
    fn blank() {
        assert_eq!(json!(tail("\na\n\n", 3)), json!(["", "a", ""]))
    }
    #[test]
    fn crlf() {
        assert_eq!(json!(tail("a\r\nb\r\n", 3)), json!(["a", "b"]))
    }
    #[test]
    fn mac() {
        assert_eq!(json!(tail("a\rb", 2)), json!(["a", "b"]))
    }
    #[test]
    fn vertical() {
        assert_eq!(json!(tail("a\u{b}b", 2)), json!(["a", "b"]))
    }
    #[test]
    fn page() {
        assert_eq!(json!(tail("a\u{c}b", 2)), json!(["a", "b"]))
    }
    #[test]
    fn unicode() {
        assert_eq!(json!(tail("一\n二\n三", 1)), json!(["三"]))
    }
    #[test]
    fn spaces() {
        assert_eq!(json!(tail(" a \n b ", 2)), json!([" a ", " b "]))
    }
    #[test]
    fn wide() {
        assert_eq!(json!(tail("a\u{2028}b\u{2029}c", 2)), json!(["b", "c"]))
    }
}
struct Instrument {
    src: Cursor<Vec<u8>>,
    bytes: usize,
    chunk: usize,
    fail: bool,
}
impl Instrument {
    fn new(size: usize) -> Self {
        Self {
            src: Cursor::new(vec![b'\n'; size]),
            bytes: 0,
            chunk: 0,
            fail: false,
        }
    }
}
impl Read for Instrument {
    fn read(&mut self, dst: &mut [u8]) -> std::io::Result<usize> {
        if self.fail {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        self.chunk = self.chunk.max(dst.len());
        let read = self.src.read(dst)?;
        self.bytes += read;
        Ok(read)
    }
}
impl Seek for Instrument {
    fn seek(&mut self, pos: SeekFrom) -> std::io::Result<u64> {
        self.src.seek(pos)
    }
}

mod bounded {
    use super::*;
    #[test]
    fn giant() {
        let max = ACTION_LOG_TAIL_MAX_BYTES;
        assert!(tail(&"x".repeat(max + 1), 1).is_empty())
    }
    #[test]
    fn exact() {
        let max = ACTION_LOG_TAIL_MAX_BYTES;
        assert_eq!(tail(&"x".repeat(max), 1)[0].len(), max)
    }
    #[test]
    fn cut() {
        let max = ACTION_LOG_TAIL_MAX_BYTES;
        let input = format!("{}\nend", "x".repeat(max));
        assert_eq!(tail(&input, 2), ["end"])
    }
    #[test]
    fn boundary() {
        let max = ACTION_LOG_TAIL_MAX_BYTES;
        let input = format!("prefix\n{}", "x".repeat(max));
        assert_eq!(tail(&input, 2)[0].len(), max)
    }
    #[test]
    fn multiple() {
        let max = ACTION_LOG_TAIL_MAX_BYTES;
        let n = ACTION_LOG_TAIL_INITIAL_CHUNK_BYTES;
        let input = format!("head\n{}\nend", "x".repeat(n * 4));
        assert_eq!(tail(&input, 2)[0].len(), n * 4);
        assert!(input.len() < max)
    }
    #[test]
    fn utf8() {
        let max = ACTION_LOG_TAIL_MAX_BYTES;
        let input = format!("a\n{}", "猫".repeat(max / 4));
        assert_eq!(tail(&input, 1)[0].chars().count(), max / 4)
    }
    #[test]
    fn invalid() {
        let max = ACTION_LOG_TAIL_MAX_BYTES;
        let mut src = Cursor::new(vec![255, b'x']);
        assert_eq!(tail_lines(&mut src, max).unwrap(), ["�x"])
    }
    #[test]
    fn short() {
        let max = ACTION_LOG_TAIL_MAX_BYTES;
        let mut r = Instrument::new(max * 2);
        assert_eq!(tail_lines(&mut r, 2).unwrap().len(), 2);
        assert_eq!(r.bytes, ACTION_LOG_TAIL_INITIAL_CHUNK_BYTES + 1)
    }
    #[test]
    fn limit() {
        let max = ACTION_LOG_TAIL_MAX_BYTES;
        let mut r = Instrument::new(max * 2);
        r.src.get_mut().fill(b'x');
        tail_lines(&mut r, 100).unwrap();
        assert_eq!(r.bytes, max + 1);
        assert_eq!(r.chunk, ACTION_LOG_TAIL_MAX_CHUNK_BYTES)
    }
    #[test]
    fn failure() {
        let max = ACTION_LOG_TAIL_MAX_BYTES;
        let mut r = Instrument::new(max);
        r.fail = true;
        assert!(tail_lines(&mut r, 3).is_err())
    }
    #[test]
    fn skip() {
        let max = ACTION_LOG_TAIL_MAX_BYTES;
        let mut r = Instrument::new(max);
        r.fail = true;
        assert!(tail_lines(&mut r, 0).unwrap().is_empty());
        assert_eq!(r.bytes, 0)
    }
}

mod logs {
    use super::*;
    #[test]
    fn gateway_start() {
        assert_eq!(action_log("gateway-start").unwrap(), "gateway-start.log")
    }
    #[test]
    fn gateway_stop() {
        assert_eq!(action_log("gateway-stop").unwrap(), "gateway-stop.log")
    }
    #[test]
    fn gateway_migrate() {
        assert_eq!(
            action_log("gateway-migrate").unwrap(),
            "gateway-migrate.log"
        )
    }
    #[test]
    fn gateway_restart() {
        assert_eq!(
            action_log("gateway-restart").unwrap(),
            "gateway-restart.log"
        )
    }
    #[test]
    fn doctor() {
        assert_eq!(action_log("doctor").unwrap(), "action-doctor.log")
    }
    #[test]
    fn security_audit() {
        assert_eq!(
            action_log("security-audit").unwrap(),
            "action-security-audit.log"
        )
    }
    #[test]
    fn backup() {
        assert_eq!(action_log("backup").unwrap(), "action-backup.log")
    }
    #[test]
    fn checkpoints_prune() {
        assert_eq!(
            action_log("checkpoints-prune").unwrap(),
            "action-checkpoints-prune.log"
        )
    }
    #[test]
    fn skills_install() {
        assert_eq!(
            action_log("skills-install").unwrap(),
            "action-skills-install.log"
        )
    }
    #[test]
    fn skills_uninstall() {
        assert_eq!(
            action_log("skills-uninstall").unwrap(),
            "action-skills-uninstall.log"
        )
    }
    #[test]
    fn skills_update() {
        assert_eq!(
            action_log("skills-update").unwrap(),
            "action-skills-update.log"
        )
    }
    #[test]
    fn curator_run() {
        assert_eq!(action_log("curator-run").unwrap(), "action-curator-run.log")
    }
    #[test]
    fn prompt_size() {
        assert_eq!(action_log("prompt-size").unwrap(), "action-prompt-size.log")
    }
    #[test]
    fn dump() {
        assert_eq!(action_log("dump").unwrap(), "action-dump.log")
    }
    #[test]
    fn config_migrate() {
        assert_eq!(
            action_log("config-migrate").unwrap(),
            "action-config-migrate.log"
        )
    }
    #[test]
    fn tools_post_setup() {
        assert_eq!(
            action_log("tools-post-setup").unwrap(),
            "action-tools-post-setup.log"
        )
    }
    #[test]
    fn computer_use_grant() {
        assert_eq!(
            action_log("computer-use-grant").unwrap(),
            "action-computer-use-grant.log"
        )
    }
}

mod providers {
    use super::*;
    #[test]
    fn builtin() {
        for s in ["", " Default ", "builtin", "built-in", "None"] {
            assert_eq!(normalize_provider(s), "")
        }
    }
    #[test]
    fn plugin() {
        assert_eq!(normalize_provider(" Custom "), "Custom")
    }
    #[test]
    fn absent() {
        assert!(discover_statuses("none", &BTreeMap::new()).is_empty())
    }
    #[test]
    fn missing() {
        let rows = discover_statuses("other", &BTreeMap::new());
        assert_eq!(rows[0]["status"], "missing");
        assert_eq!(rows[0]["configured"], false)
    }
    #[test]
    fn order() {
        let rows = discover_statuses(
            "b",
            &[
                ("z".into(), ProviderInfo::default()),
                ("a".into(), ProviderInfo::default()),
            ]
            .into(),
        );
        assert_eq!(
            rows.iter()
                .map(|r| r["name"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["a", "b", "z"]
        )
    }
    #[test]
    fn discover() {
        let p = ProviderInfo {
            available: true,
            description: "test".into(),
            ..Default::default()
        };
        let rows = discover_statuses("active", &[("active".into(), p)].into());
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["description"], "test");
        assert_eq!(rows[0]["status"], "ready")
    }
    #[test]
    fn private() {
        let p = ProviderInfo {
            env: [("KEY".into(), "hidden".into())].into(),
            data: json!({"secret":"hidden"}),
            ..Default::default()
        };
        assert!(!json!(discover_statuses("", &[("p".into(), p)].into()))
            .to_string()
            .contains("hidden"))
    }
    #[test]
    fn parked() {
        let p = ProviderInfo {
            parked: true,
            available: true,
            ..Default::default()
        };
        assert_eq!(p.status(true), "unavailable");
        assert!(!p.ready())
    }
    #[test]
    fn dependencies() {
        let p = ProviderInfo {
            available: true,
            setup: json!({"dependencies_installed":false}),
            ..Default::default()
        };
        assert_eq!(p.status(false), "unavailable")
    }
    #[test]
    fn no_fields() {
        assert_eq!(ProviderInfo::default().status(true), "unavailable")
    }
    #[test]
    fn unavailable() {
        let p = ProviderInfo {
            schema: json!([{"key":"x"}]),
            ..Default::default()
        };
        assert_eq!(p.status(true), "needs_config")
    }
    #[test]
    fn optional() {
        let p = ProviderInfo {
            available: true,
            schema: json!([{"key":"x"}]),
            ..Default::default()
        };
        assert!(p.ready())
    }
    #[test]
    fn required() {
        let p = ProviderInfo {
            available: true,
            schema: json!([{"key":"x","required":true}]),
            ..Default::default()
        };
        assert!(!p.ready())
    }
    #[test]
    fn secret() {
        let p = ProviderInfo {
            available: true,
            schema: json!([{"key":"x","required":true,"secret":true,"env_var":"KEY"}]),
            env: [("KEY".into(), "value".into())].into(),
            ..Default::default()
        };
        assert!(p.ready())
    }
    #[test]
    fn empty_secret() {
        let p = ProviderInfo {
            available: true,
            schema: json!([{"key":"x","required":true,"secret":true,"env_var":"KEY"}]),
            env: [("KEY".into(), "".into())].into(),
            ..Default::default()
        };
        assert!(!p.ready())
    }
    #[test]
    fn stored_secret() {
        let p = ProviderInfo {
            available: true,
            schema: json!([{"key":"x","required":true,"secret":true}]),
            data: json!({"x":"value"}),
            ..Default::default()
        };
        assert!(p.ready())
    }
    #[test]
    fn conditional() {
        let mut p = ProviderInfo {
            available: true,
            schema: json!([{"key":"x","required":true,"when":{"mode":"remote"}}]),
            ..Default::default()
        };
        assert!(p.ready());
        p.data = json!({"mode":"remote"});
        assert!(!p.ready())
    }
    #[test]
    fn boolean() {
        let p = ProviderInfo {
            available: true,
            schema: json!([{"key":"x","required":true,"default":false}]),
            ..Default::default()
        };
        assert!(p.ready())
    }
    #[test]
    fn number() {
        let p = ProviderInfo {
            available: true,
            schema: json!([{"key":"x","required":true,"default":0}]),
            ..Default::default()
        };
        assert!(p.ready())
    }
    #[test]
    fn invalid() {
        let p = ProviderInfo {
            available: true,
            schema: json!([{"key":"x","required":true,"type":"bool"}]),
            data: json!({"x":"bad"}),
            ..Default::default()
        };
        assert_eq!(p.configured(), Err(400));
        assert!(!p.ready())
    }
}
