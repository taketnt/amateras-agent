use amateras_agent::{
    gateway::{
        session_contract::{ExecutionState, SessionHandle, SessionRef},
        session_controls::AuthorityConnection,
        session_queued_controls::*,
    },
    persistence::authority::admissions::{AdmissionIntent, AdmissionRecord, AdmissionStatus},
};
use serde_json::{json, Value};
fn record(payload: Value) -> AdmissionRecord {
    AdmissionRecord {
        seq: 2,
        admission_id: "ticket".into(),
        request_id: "input".into(),
        principal_id: "private".into(),
        target_session_id: "s".into(),
        payload: payload.as_object().unwrap().clone(),
        intent: AdmissionIntent::Queue,
        status: AdmissionStatus::Queued,
        outcome: None,
        owner_epoch: Some(2),
        generation: None,
        started_at: None,
    }
}
fn snapshot() -> QueueSnapshot {
    QueueSnapshot {
        handle: SessionHandle {
            session_ref: SessionRef {
                profile_id: "work".into(),
                session_id: "s".into(),
            },
            instance_id: "inst".into(),
            authority_epoch: 4,
            revision: 9,
            execution_generation: 3,
            execution_state: ExecutionState::Running,
        },
        stops: 5,
        running: Some("running".into()),
    }
}
fn show(row: &AdmissionRecord) -> Value {
    pending_receipt(row, "work", 4, "cli", true).unwrap()
}

mod interactive {
    use super::*;
    #[test]
    fn desktop() {
        let r = record(json!({"text":"hi"}));
        assert_eq!(
            queued_controls(&r, "desktop", true),
            ["steer", "replace", "send_next"]
        );
        assert_eq!(queued_controls(&r, "desktop", false), ["steer", "replace"]);
    }
    #[test]
    fn cli() {
        let r = record(json!({"text":"hi"}));
        assert_eq!(
            queued_controls(&r, "cli", true),
            ["steer", "replace", "send_next"]
        );
        assert_eq!(queued_controls(&r, "cli", false), ["steer", "replace"]);
    }
    #[test]
    fn tui() {
        let r = record(json!({"text":"hi"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
        assert_eq!(queued_controls(&r, "tui", false), ["steer", "replace"]);
    }
    #[test]
    fn gui() {
        let r = record(json!({"text":"hi"}));
        assert_eq!(
            queued_controls(&r, "gui", true),
            ["steer", "replace", "send_next"]
        );
        assert_eq!(queued_controls(&r, "gui", false), ["steer", "replace"]);
    }
    #[test]
    fn acp() {
        let r = record(json!({"text":"hi"}));
        assert_eq!(
            queued_controls(&r, "acp", true),
            ["steer", "replace", "send_next"]
        );
        assert_eq!(queued_controls(&r, "acp", false), ["steer", "replace"]);
    }
}

mod producers {
    use super::*;
    #[test]
    fn source_local() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "local", true).is_empty());
    }
    #[test]
    fn source_app() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "app", true).is_empty());
    }
    #[test]
    fn source_webapp() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "webapp", true).is_empty());
    }
    #[test]
    fn source_cron() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "cron", true).is_empty());
    }
    #[test]
    fn source_kanban() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "kanban", true).is_empty());
    }
    #[test]
    fn source_bot_room() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "bot_room", true).is_empty());
    }
    #[test]
    fn source_a2a() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "a2a", true).is_empty());
    }
    #[test]
    fn source_slack() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "slack", true).is_empty());
    }
    #[test]
    fn source_telegram() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "telegram", true).is_empty());
    }
    #[test]
    fn source_external() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "external", true).is_empty());
    }
    #[test]
    fn source_api() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "api", true).is_empty());
    }
    #[test]
    fn source_unknown() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "unknown", true).is_empty());
    }
    #[test]
    fn source_uppercase() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "CLI", true).is_empty());
    }
    #[test]
    fn source_cli_space() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "cli ", true).is_empty());
    }
    #[test]
    fn source_empty() {
        assert!(queued_controls(&record(json!({"text":"hello"})), "", true).is_empty());
    }
}

mod commands {
    use super::*;
    #[test]
    fn command() {
        let r = record(json!({"text":"/help"}));
        assert_eq!(queued_controls(&r, "tui", true), ["replace", "send_next"]);
    }
    #[test]
    fn with_args() {
        let r = record(json!({"text":"/model foo"}));
        assert_eq!(queued_controls(&r, "tui", true), ["replace", "send_next"]);
    }
    #[test]
    fn alias() {
        let r = record(json!({"text":"/quit@agent"}));
        assert_eq!(queued_controls(&r, "tui", true), ["replace", "send_next"]);
    }
    #[test]
    fn after_space() {
        let r = record(json!({"text":"  /stop"}));
        assert_eq!(queued_controls(&r, "tui", true), ["replace", "send_next"]);
    }
    #[test]
    fn after_newline() {
        let r = record(json!({"text":"\n/undo"}));
        assert_eq!(queued_controls(&r, "tui", true), ["replace", "send_next"]);
    }
    #[test]
    fn file_prefix() {
        let r = record(json!({"text":"@file:notes\n/help"}));
        assert_eq!(queued_controls(&r, "tui", true), ["replace", "send_next"]);
    }
    #[test]
    fn image_prefix() {
        let r = record(json!({"text":"@image:a\n/run"}));
        assert_eq!(queued_controls(&r, "tui", true), ["replace", "send_next"]);
    }
    #[test]
    fn url_prefix() {
        let r = record(json!({"text":"@url:x\n/go"}));
        assert_eq!(queued_controls(&r, "tui", true), ["replace", "send_next"]);
    }
    #[test]
    fn mixed() {
        let r = record(json!({"text":"@FILE:a\n@IMAGE:b\n  /undo"}));
        assert_eq!(queued_controls(&r, "tui", true), ["replace", "send_next"]);
    }
    #[test]
    fn unicode() {
        let r = record(json!({"text":"/質問"}));
        assert_eq!(queued_controls(&r, "tui", true), ["replace", "send_next"]);
    }
    #[test]
    fn with_tab() {
        let r = record(json!({"text":"/cmd\targ"}));
        assert_eq!(queued_controls(&r, "tui", true), ["replace", "send_next"]);
    }
}

mod plain {
    use super::*;
    #[test]
    fn path() {
        let r = record(json!({"text":"/tmp/report.pdf"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn home() {
        let r = record(json!({"text":"/Users/user/test"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn root() {
        let r = record(json!({"text":"/"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn double() {
        let r = record(json!({"text":"//server/path"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn path_space() {
        let r = record(json!({"text":"/opt/x y"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn relative() {
        let r = record(json!({"text":"./path"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn ordinary() {
        let r = record(json!({"text":"hello"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn unicode() {
        let r = record(json!({"text":"こんにちは"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn inline() {
        let r = record(json!({"text":"use /help"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn windows() {
        let r = record(json!({"text":"C:\\files"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn reference() {
        let r = record(json!({"text":"@file:notes\nquestion"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn second_line() {
        let r = record(json!({"text":"first\n/help"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn text_after_path() {
        let r = record(json!({"text":"/foo/bar /stop"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn url() {
        let r = record(json!({"text":"https://example.org"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn quoted() {
        let r = record(json!({"text":"\"/stop\""}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn bang() {
        let r = record(json!({"text":"!hello"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn hash() {
        let r = record(json!({"text":"#title"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn emoji() {
        let r = record(json!({"text":"😀"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
    #[test]
    fn plain_multiline() {
        let r = record(json!({"text":"a\nb"}));
        assert_eq!(
            queued_controls(&r, "tui", true),
            ["steer", "replace", "send_next"]
        );
    }
}

mod whole_turn {
    use super::*;
    #[test]
    fn hidden() {
        let r = record(json!({"text":"ok","display_v1":{"kind":"hidden"}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn model() {
        let r = record(json!({"text":"ok","cli_turn_v1":{"model_override":{}}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn api() {
        let r = record(json!({"text":"ok","cli_turn_v1":{"api_text":"secret"}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn author() {
        let r = record(json!({"text":"ok","cli_turn_v1":{"turn_author":{}}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn false_flag() {
        let r = record(json!({"text":"ok","cli_turn_v1":{"clarify_batch":false}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn bad_batch() {
        let r = record(json!({"text":"ok","cli_turn_v1":{"clarify_batch":1}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_flag() {
        let r = record(json!({"text":"ok","cli_turn_v1":{"clarify_batch":true,"other":true}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn array() {
        let r = record(json!({"text":"ok","cli_turn_v1":[]}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn null_turn() {
        let r = record(json!({"text":"ok","cli_turn_v1":null}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn empty() {
        let r = record(json!({"text":""}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn spaces() {
        let r = record(json!({"text":" \t "}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn list() {
        let r = record(json!({"text":[]}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn number() {
        let r = record(json!({"text":1}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn boolean() {
        let r = record(json!({"text":true}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn no_text() {
        let r = record(json!({"text":null}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_attachments_v1() {
        let r = record(json!({"text":"ok","attachments_v1":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_native_text_v1() {
        let r = record(json!({"text":"ok","native_text_v1":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_api_turn_v1() {
        let r = record(json!({"text":"ok","api_turn_v1":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_automation() {
        let r = record(json!({"text":"ok","automation":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_local_automation_v1() {
        let r = record(json!({"text":"ok","local_automation_v1":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_model_override() {
        let r = record(json!({"text":"ok","model_override":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_finite_v1() {
        let r = record(json!({"text":"ok","finite_v1":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_reply_to() {
        let r = record(json!({"text":"ok","reply_to":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_api_text() {
        let r = record(json!({"text":"ok","api_text":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_hidden() {
        let r = record(json!({"text":"ok","hidden":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_unknown() {
        let r = record(json!({"text":"ok","unknown":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_tools() {
        let r = record(json!({"text":"ok","tools":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_voice_context() {
        let r = record(json!({"text":"ok","voice_context":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_client() {
        let r = record(json!({"text":"ok","client":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_turn_author() {
        let r = record(json!({"text":"ok","turn_author":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_title_preview() {
        let r = record(json!({"text":"ok","title_preview":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_media() {
        let r = record(json!({"text":"ok","media":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_input() {
        let r = record(json!({"text":"ok","input":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_surface() {
        let r = record(json!({"text":"ok","surface":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
    #[test]
    fn extra_clarify_batch() {
        let r = record(json!({"text":"ok","clarify_batch":{}}));
        assert_eq!(queued_controls(&r, "desktop", true), ["send_next"]);
        assert!(queued_controls(&r, "desktop", false).is_empty());
    }
}

mod metadata {
    use super::*;
    #[test]
    fn surface() {
        let r = record(json!({"text":"test","surface_v1":{"surface":"cli"}}));
        assert_eq!(queued_controls(&r, "gui", false), ["steer", "replace"]);
    }
    #[test]
    fn client() {
        let r = record(json!({"text":"test","surface_v1":{"client":{"name":"desktop"}}}));
        assert_eq!(queued_controls(&r, "gui", false), ["steer", "replace"]);
    }
    #[test]
    fn batch() {
        let r = record(json!({"text":"test","cli_turn_v1":{"clarify_batch":true}}));
        assert_eq!(queued_controls(&r, "gui", false), ["steer", "replace"]);
    }
    #[test]
    fn empty_turn() {
        let r = record(json!({"text":"test","cli_turn_v1":{}}));
        assert_eq!(queued_controls(&r, "gui", false), ["steer", "replace"]);
    }
    #[test]
    fn empty_display() {
        let r = record(json!({"text":"test","display_v1":{}}));
        assert_eq!(queued_controls(&r, "gui", false), ["steer", "replace"]);
    }
    #[test]
    fn null_reply() {
        let r = record(json!({"text":"test","display_v1":{"reply_to":null}}));
        assert_eq!(queued_controls(&r, "gui", false), ["steer", "replace"]);
    }
    #[test]
    fn empty_reply() {
        let r = record(json!({"text":"test","display_v1":{"reply_to":{}}}));
        assert_eq!(queued_controls(&r, "gui", false), ["steer", "replace"]);
    }
    #[test]
    fn title() {
        let r = record(json!({"text":"test","display_v1":{"title_preview":"x"}}));
        assert_eq!(queued_controls(&r, "gui", false), ["steer", "replace"]);
    }
    #[test]
    fn operator() {
        let r = record(json!({"text":"test","local_operator_v1":true}));
        assert_eq!(queued_controls(&r, "gui", false), ["steer", "replace"]);
    }
}

mod view {
    use super::*;
    #[test]
    fn quote() {
        let r = record(json!({"text":"Q","display_v1":{"reply_to":{"excerpt":"quote"}}}));
        assert_eq!(show(&r)["controls"], json!(["replace", "send_next"]));
    }
    #[test]
    fn native() {
        let r = record(
            json!({"native_text_v1":{"event":{"text":"hi","route":"private"},"automation":{"id":1}}}),
        );
        let v = show(&r);
        assert_eq!(v["text"], "hi");
        assert_eq!(v["automation"], true);
        assert!(!v.to_string().contains("private"));
    }
    #[test]
    fn public_first() {
        let r = record(json!({"text":"visible","native_text_v1":{"event":{"text":"private"}}}));
        assert_eq!(show(&r)["text"], "visible");
    }
    #[test]
    fn empty() {
        assert_eq!(show(&record(json!({})))["text"], "");
    }
    #[test]
    fn client() {
        let r =
            record(json!({"surface_v1":{"client":{"name":"app","kind":"desktop","version":"1"}}}));
        assert_eq!(
            show(&r)["client"],
            json!({"name":"app","kind":"desktop","version":"1"})
        );
    }
    #[test]
    fn unknown_kind() {
        let r = record(json!({"surface_v1":{"client":{"name":"app","kind":"extra"}}}));
        assert_eq!(show(&r)["client"], json!({"name":"app"}));
    }
    #[test]
    fn client_private() {
        let r = record(json!({"surface_v1":{"client":{"name":"app","secret":"private"}}}));
        assert!(show(&r).get("client").is_none());
    }
    #[test]
    fn hidden() {
        assert_eq!(
            show(&record(json!({"display_v1":{"kind":"hidden"}})))["display_kind"],
            "hidden"
        );
    }
    #[test]
    fn identity() {
        let r = record(json!({"text":"hello"}));
        let v = show(&r);
        assert_eq!(v["input_id"], "input");
        assert_eq!(v["admission_id"], "ticket");
        assert_eq!(v["ref"], json!({"profile_id":"work","session_id":"s"}));
        assert_eq!(v["sequence"], 2);
        assert_eq!(v["authority_epoch"], 2);
    }
    #[test]
    fn fallback_epoch() {
        let mut r = record(json!({}));
        r.owner_epoch = None;
        assert_eq!(show(&r)["authority_epoch"], 4);
    }
    #[test]
    fn transfer() {
        let mut r = record(json!({}));
        r.status = AdmissionStatus::Terminal;
        r.outcome = Some("steering".into());
        r.generation = Some(3);
        let v = show(&r);
        assert_eq!(v["status"], "started");
        assert_eq!(v["steering"], true);
        assert_eq!(v["execution_generation"], 3);
        assert!(v["outcome"].is_null());
    }
}

mod redacted {
    use super::*;
    #[test]
    fn attachments_v1() {
        let r = record(
            json!({"text":"visible","attachments_v1":{"secret":"private","path":"private"}}),
        );
        let v = show(&r);
        assert_eq!(v["text"], "visible");
        assert!(!v.to_string().contains("private"));
    }
    #[test]
    fn local_automation_v1() {
        let r = record(
            json!({"text":"visible","local_automation_v1":{"secret":"private","path":"private"}}),
        );
        let v = show(&r);
        assert_eq!(v["text"], "visible");
        assert!(!v.to_string().contains("private"));
    }
    #[test]
    fn api_turn_v1() {
        let r =
            record(json!({"text":"visible","api_turn_v1":{"secret":"private","path":"private"}}));
        let v = show(&r);
        assert_eq!(v["text"], "visible");
        assert!(!v.to_string().contains("private"));
    }
    #[test]
    fn display_v1() {
        let r =
            record(json!({"text":"visible","display_v1":{"secret":"private","path":"private"}}));
        let v = show(&r);
        assert_eq!(v["text"], "visible");
        assert!(!v.to_string().contains("private"));
    }
    #[test]
    fn local_operator_v1() {
        let r = record(
            json!({"text":"visible","local_operator_v1":{"secret":"private","path":"private"}}),
        );
        let v = show(&r);
        assert_eq!(v["text"], "visible");
        assert!(!v.to_string().contains("private"));
    }
    #[test]
    fn cli_turn_v1() {
        let r =
            record(json!({"text":"visible","cli_turn_v1":{"secret":"private","path":"private"}}));
        let v = show(&r);
        assert_eq!(v["text"], "visible");
        assert!(!v.to_string().contains("private"));
    }
    #[test]
    fn surface_v1() {
        let r =
            record(json!({"text":"visible","surface_v1":{"secret":"private","path":"private"}}));
        let v = show(&r);
        assert_eq!(v["text"], "visible");
        assert!(!v.to_string().contains("private"));
    }
    #[test]
    fn native_text_v1() {
        let r = record(
            json!({"text":"visible","native_text_v1":{"secret":"private","path":"private"}}),
        );
        let v = show(&r);
        assert_eq!(v["text"], "visible");
        assert!(!v.to_string().contains("private"));
    }
    #[test]
    fn tools() {
        let r = record(json!({"text":"visible","tools":{"secret":"private","path":"private"}}));
        let v = show(&r);
        assert_eq!(v["text"], "visible");
        assert!(!v.to_string().contains("private"));
    }
    #[test]
    fn unknown() {
        let r = record(json!({"text":"visible","unknown":{"secret":"private","path":"private"}}));
        let v = show(&r);
        assert_eq!(v["text"], "visible");
        assert!(!v.to_string().contains("private"));
    }
}

mod invalid_storage {
    use super::*;
    #[test]
    fn negative_seq() {
        let mut r = record(json!({}));
        r.seq = -1;
        assert!(queue_receipt(&r, "work", 4).is_err());
    }
    #[test]
    fn zero_seq() {
        let mut r = record(json!({}));
        r.seq = 0;
        assert!(queue_receipt(&r, "work", 4).is_err());
    }
    #[test]
    fn negative_epoch() {
        let mut r = record(json!({}));
        r.owner_epoch = Some(-1);
        assert!(queue_receipt(&r, "work", 4).is_err());
    }
    #[test]
    fn zero_epoch() {
        let mut r = record(json!({}));
        r.owner_epoch = Some(0);
        assert!(queue_receipt(&r, "work", 4).is_err());
    }
    #[test]
    fn generation() {
        let mut r = record(json!({}));
        r.generation = Some(-2);
        assert!(queue_receipt(&r, "work", 4).is_err());
    }
    #[test]
    fn session() {
        let mut r = record(json!({}));
        r.target_session_id.clear();
        assert!(queue_receipt(&r, "work", 4).is_err());
    }
    #[test]
    fn id() {
        let mut r = record(json!({}));
        r.admission_id.clear();
        assert!(queue_receipt(&r, "work", 4).is_err());
    }
}

mod race {
    use super::*;
    #[test]
    fn same_held() {
        let a = snapshot();
        let b = snapshot();
        assert_eq!(
            a.sent_next(&b, "next", true),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: false,
                interrupt: None
            }
        );
    }
    #[test]
    fn same_released() {
        let a = snapshot();
        let b = snapshot();
        assert_eq!(
            a.sent_next(&b, "next", false),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: true,
                interrupt: Some("running".into())
            }
        );
    }
    #[test]
    fn new_stop_held() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.stops += 1;
        assert_eq!(
            a.sent_next(&b, "next", true),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: false,
                interrupt: None
            }
        );
    }
    #[test]
    fn new_stop_released() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.stops += 1;
        assert_eq!(
            a.sent_next(&b, "next", false),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: false,
                interrupt: None
            }
        );
    }
    #[test]
    fn new_turn_held() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.running = Some("different".into());
        assert_eq!(
            a.sent_next(&b, "next", true),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: false,
                interrupt: None
            }
        );
    }
    #[test]
    fn new_turn_released() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.running = Some("different".into());
        assert_eq!(
            a.sent_next(&b, "next", false),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: true,
                interrupt: None
            }
        );
    }
    #[test]
    fn same_ticket_held() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.running = Some("next".into());
        assert_eq!(
            a.sent_next(&b, "next", true),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: false,
                interrupt: None
            }
        );
    }
    #[test]
    fn same_ticket_released() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.running = Some("next".into());
        assert_eq!(
            a.sent_next(&b, "next", false),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: true,
                interrupt: None
            }
        );
    }
    #[test]
    fn new_generation_held() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.handle.execution_generation += 1;
        assert_eq!(
            a.sent_next(&b, "next", true),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: false,
                interrupt: None
            }
        );
    }
    #[test]
    fn new_generation_released() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.handle.execution_generation += 1;
        assert_eq!(
            a.sent_next(&b, "next", false),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: true,
                interrupt: None
            }
        );
    }
    #[test]
    fn ended_held() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.running = None;
        assert_eq!(
            a.sent_next(&b, "next", true),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: false,
                interrupt: None
            }
        );
    }
    #[test]
    fn ended_released() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.running = None;
        assert_eq!(
            a.sent_next(&b, "next", false),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: true,
                interrupt: None
            }
        );
    }
    #[test]
    fn revision_held() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.handle.revision += 1;
        assert_eq!(
            a.sent_next(&b, "next", true),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: false,
                interrupt: None
            }
        );
    }
    #[test]
    fn revision_released() {
        let a = snapshot();
        let b = snapshot();
        let mut b = b;
        b.handle.revision += 1;
        assert_eq!(
            a.sent_next(&b, "next", false),
            QueueChange::SentNext {
                admission: "next".into(),
                resume: true,
                interrupt: Some("running".into())
            }
        );
    }
}

mod context {
    use super::*;
    #[test]
    fn epoch() {
        let a =
            AuthorityConnection::new("work", "inst", &json!({"user_id":"owner"}), false).unwrap();
        let mut q = snapshot();
        q.handle.authority_epoch = 5;
        assert!(q.validate(&a, "s", 4).is_err());
    }
    #[test]
    fn sid() {
        let a =
            AuthorityConnection::new("work", "inst", &json!({"user_id":"owner"}), false).unwrap();
        let mut q = snapshot();
        q.handle.session_ref.session_id = "else".into();
        assert!(q.validate(&a, "s", 4).is_err());
    }
    #[test]
    fn profile() {
        let a =
            AuthorityConnection::new("work", "inst", &json!({"user_id":"owner"}), false).unwrap();
        let mut q = snapshot();
        q.handle.session_ref.profile_id = "other".into();
        assert!(q.validate(&a, "s", 4).is_err());
    }
    #[test]
    fn instance() {
        let a =
            AuthorityConnection::new("work", "inst", &json!({"user_id":"owner"}), false).unwrap();
        let mut q = snapshot();
        q.handle.instance_id.clear();
        assert!(q.validate(&a, "s", 4).is_err());
    }
    #[test]
    fn generation() {
        let a =
            AuthorityConnection::new("work", "inst", &json!({"user_id":"owner"}), false).unwrap();
        let mut q = snapshot();
        q.handle.execution_generation = u64::MAX;
        assert!(q.validate(&a, "s", 4).is_err());
    }
}
