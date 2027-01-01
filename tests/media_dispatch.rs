#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::{
    gateway::{
        runtime_bootstrap::Grant,
        session_controls::{AuthorityConnection, ControlResult},
    },
    tui_gateway::{contracts::base::PROTOCOL, method_ctx::Handler, session_transports::Transport},
};
use serde_json::{json, Value};
use std::path::Path;
use temp::Temp;

fn grant(scope: &str) -> Grant {
    Grant {
        subject: "owner".into(),
        profile_id: "work".into(),
        instance_id: "here".into(),
        purpose: "interactive".into(),
        scope: scope.into(),
        via: None,
        refuse_restart_wait: false,
        capabilities: ["read", "submit", "control", "approve", "respond", "create"]
            .into_iter()
            .map(|s| format!("session:{s}"))
            .collect(),
    }
}
fn transport(scope: &str) -> Transport {
    Transport::new(
        grant(scope),
        "epoch",
        1,
        json!({"sources":[],"parameters":[]}),
    )
    .unwrap()
}

use amateras_agent::gateway::session_contract::AuthorityRefusal;
#[derive(Default)]
struct Owner {
    revoked: bool,
    reply: Option<Value>,
    calls: Vec<Value>,
    busy: bool,
}
fn receipt() -> Value {
    json!({"admission_id":"a","ref":{"profile_id":"work","session_id":"s"},"sequence":1,"status":"started","outcome":null,"authority_epoch":1,"execution_generation":1})
}
impl Handler for Owner {
    fn owns(&self, _: &AuthorityConnection, sid: &str) -> bool {
        !self.revoked && sid == "s"
    }
    fn call(&mut self, _: &AuthorityConnection, name: &str, p: &Value) -> ControlResult {
        if name == "session.resume" {
            return Ok(
                json!({"session_id":"s","stored_session_id":"s","messages":[],"message_count":0,"running":false,"authority_epoch":1,"replay_epoch":"epoch","last_sequence":0,"subscription_id":"sub","revision":1,"execution_generation":0,"pending":[],"prompts":[],"info":{"desktop_protocol":PROTOCOL}}),
            );
        }

        if name != "prompt.submit" {
            return Err(AuthorityRefusal::new("unsupported"));
        }
        self.calls.push(p.clone());
        if self.busy {
            return Err(AuthorityRefusal::new("busy"));
        }
        Ok(self.reply.clone().unwrap_or_else(receipt))
    }
}
fn rpc(t: &mut Transport, h: &mut Owner, method: &str, p: Value) -> Value {
    let q = json!({"jsonrpc":"2.0","id":7,"method":method,"params":p});
    let r = t.receive(h, &q.to_string(), 0).unwrap();
    assert_eq!(r["id"], 7);
    r
}
fn ok(t: &mut Transport, h: &mut Owner, method: &str, p: Value) -> Value {
    let r = rpc(t, h, method, p);
    assert!(r.get("error").is_none(), "{r}");
    r["result"].clone()
}
fn setup(temp: &Temp) -> (Transport, Owner) {
    let mut t = transport("profile");
    let mut h = Owner::default();
    ok(&mut t, &mut h, "session.resume", json!({"session_id":"s"}));
    t.enable_media("s", &temp.0.join("cache"), probe).unwrap();
    (t, h)
}
fn probe(data: &[u8], _: &str) -> Option<&'static str> {
    match data.first()? {
        b'A' => Some("audio"),
        b'V' => Some("video"),
        b'X' => Some("image"),
        _ => None,
    }
}

fn snap(t: &mut Transport, h: &mut Owner) -> Value {
    ok(
        t,
        h,
        "image.attach_bytes",
        json!({"session_id":"s","data":"R0lGODlhAQACAA=="}),
    )
}
fn prompt() -> Value {
    json!({"session_id":"s","text":"hi","submission_id":"id"})
}
fn send(t: &mut Transport, h: &mut Owner) {
    ok(t, h, "prompt.submit", prompt());
}
fn last(h: &Owner) -> &Value {
    h.calls.last().unwrap()
}

mod negotiation {
    use super::*;
    #[test]
    fn webapp_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"webapp","name":"agent"}}),
        );
        ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn webapp_named_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"webapp","name":"agent"}}),
        );
        let r = ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn webapp_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"webapp","name":"agent"}}),
        );
        snap(&mut t, &mut h);
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn webapp_named_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"webapp","name":"agent"}}),
        );
        let r = snap(&mut t, &mut h);
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn desktop_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"desktop","name":"agent"}}),
        );
        ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn desktop_named_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"desktop","name":"agent"}}),
        );
        let r = ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn desktop_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"desktop","name":"agent"}}),
        );
        snap(&mut t, &mut h);
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn desktop_named_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"desktop","name":"agent"}}),
        );
        let r = snap(&mut t, &mut h);
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn tui_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"tui","name":"agent"}}),
        );
        ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn tui_named_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"tui","name":"agent"}}),
        );
        let r = ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn tui_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"tui","name":"agent"}}),
        );
        snap(&mut t, &mut h);
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn tui_named_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"tui","name":"agent"}}),
        );
        let r = snap(&mut t, &mut h);
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn mobile_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"mobile","name":"agent"}}),
        );
        ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn mobile_named_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"mobile","name":"agent"}}),
        );
        let r = ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn mobile_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"mobile","name":"agent"}}),
        );
        snap(&mut t, &mut h);
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn mobile_named_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"mobile","name":"agent"}}),
        );
        let r = snap(&mut t, &mut h);
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn custom_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"custom","name":"agent"}}),
        );
        ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn custom_named_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"custom","name":"agent"}}),
        );
        let r = ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn custom_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"custom","name":"agent"}}),
        );
        snap(&mut t, &mut h);
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn custom_named_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "client.capabilities",
            json!({"client":{"kind":"custom","name":"agent"}}),
        );
        let r = snap(&mut t, &mut h);
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn anonymous_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn anonymous_named_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn anonymous_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn anonymous_named_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = snap(&mut t, &mut h);
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn describe_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(&mut t, &mut h, "runtime.describe", json!({}));
        ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn describe_named_audio() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(&mut t, &mut h, "runtime.describe", json!({}));
        let r = ok(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","ext":"mp4","data":"QQ=="}),
        );
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
    #[test]
    fn describe_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(&mut t, &mut h, "runtime.describe", json!({}));
        snap(&mut t, &mut h);
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn describe_named_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(&mut t, &mut h, "runtime.describe", json!({}));
        let r = snap(&mut t, &mut h);
        let mut q = prompt();
        q["attachments"] = json!([{"path":r["path"],"mime":r["mime"]}]);
        ok(&mut t, &mut h, "prompt.submit", q.clone());
        assert_eq!(last(&h), &q);
    }
}

mod invalid_receipts {
    use super::*;
    #[test]
    fn missing() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut reply = receipt();
        reply["admission_id"] = json!(null);
        h.reply = Some(reply);
        let r = rpc(&mut t, &mut h, "prompt.submit", prompt());
        assert_eq!(r["error"]["code"], -32603, "{r}");
        h.reply = None;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn bad_sequence() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut reply = receipt();
        reply["sequence"] = json!(false);
        h.reply = Some(reply);
        let r = rpc(&mut t, &mut h, "prompt.submit", prompt());
        assert_eq!(r["error"]["code"], -32603, "{r}");
        h.reply = None;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn bad_epoch() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut reply = receipt();
        reply["authority_epoch"] = json!("1");
        h.reply = Some(reply);
        let r = rpc(&mut t, &mut h, "prompt.submit", prompt());
        assert_eq!(r["error"]["code"], -32603, "{r}");
        h.reply = None;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn bad_status() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut reply = receipt();
        reply["status"] = json!("error");
        h.reply = Some(reply);
        let r = rpc(&mut t, &mut h, "prompt.submit", prompt());
        assert_eq!(r["error"]["code"], -32603, "{r}");
        h.reply = None;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn bad_result() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut reply = receipt();
        reply["outcome"] = json!(false);
        h.reply = Some(reply);
        let r = rpc(&mut t, &mut h, "prompt.submit", prompt());
        assert_eq!(r["error"]["code"], -32603, "{r}");
        h.reply = None;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn bad_generation() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut reply = receipt();
        reply["execution_generation"] = json!({});
        h.reply = Some(reply);
        let r = rpc(&mut t, &mut h, "prompt.submit", prompt());
        assert_eq!(r["error"]["code"], -32603, "{r}");
        h.reply = None;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn unexpected() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut reply = receipt();
        reply["debug"] = json!(true);
        h.reply = Some(reply);
        let r = rpc(&mut t, &mut h, "prompt.submit", prompt());
        assert_eq!(r["error"]["code"], -32603, "{r}");
        h.reply = None;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn no_ref() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut reply = receipt();
        reply["ref"] = json!(null);
        h.reply = Some(reply);
        let r = rpc(&mut t, &mut h, "prompt.submit", prompt());
        assert_eq!(r["error"]["code"], -32603, "{r}");
        h.reply = None;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn profile() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut reply = receipt();
        reply["ref"] = json!({"profile_id":"other","session_id":"s"});
        h.reply = Some(reply);
        let r = rpc(&mut t, &mut h, "prompt.submit", prompt());
        assert_eq!(r["error"]["code"], -32603, "{r}");
        h.reply = None;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn session() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut reply = receipt();
        reply["ref"] = json!({"profile_id":"work","session_id":"other"});
        h.reply = Some(reply);
        let r = rpc(&mut t, &mut h, "prompt.submit", prompt());
        assert_eq!(r["error"]["code"], -32603, "{r}");
        h.reply = None;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
}

mod permissions {
    use super::*;
    #[test]
    fn image_attach_other_session() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach",
            json!({"session_id":"other","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_attach_wrong_profile() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach",
            json!({"session_id":"s","path":"unknown","profile":"wrong"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_attach_extra() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach",
            json!({"session_id":"s","path":"unknown","caller":"owner"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_attach_closed() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.close();
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach",
            json!({"session_id":"s","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_attach_draining() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.draining(true);
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach",
            json!({"session_id":"s","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_attach_revoked() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        h.revoked = true;
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach",
            json!({"session_id":"s","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_other_session() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach",
            json!({"session_id":"other","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_wrong_profile() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach",
            json!({"session_id":"s","path":"unknown","profile":"wrong"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_extra() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach",
            json!({"session_id":"s","path":"unknown","caller":"owner"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_closed() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.close();
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach",
            json!({"session_id":"s","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_draining() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.draining(true);
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach",
            json!({"session_id":"s","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_revoked() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        h.revoked = true;
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach",
            json!({"session_id":"s","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_attach_bytes_other_session() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach_bytes",
            json!({"session_id":"other","data":"QQ==","ext":"wav"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_attach_bytes_wrong_profile() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach_bytes",
            json!({"session_id":"s","data":"QQ==","ext":"wav","profile":"wrong"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_attach_bytes_extra() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach_bytes",
            json!({"session_id":"s","data":"QQ==","ext":"wav","caller":"owner"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_attach_bytes_closed() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.close();
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach_bytes",
            json!({"session_id":"s","data":"QQ==","ext":"wav"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_attach_bytes_draining() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.draining(true);
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach_bytes",
            json!({"session_id":"s","data":"QQ==","ext":"wav"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_attach_bytes_revoked() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        h.revoked = true;
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach_bytes",
            json!({"session_id":"s","data":"QQ==","ext":"wav"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_bytes_other_session() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"other","data":"QQ==","ext":"wav"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_bytes_wrong_profile() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","data":"QQ==","ext":"wav","profile":"wrong"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_bytes_extra() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","data":"QQ==","ext":"wav","caller":"owner"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_bytes_closed() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.close();
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","data":"QQ==","ext":"wav"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_bytes_draining() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.draining(true);
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","data":"QQ==","ext":"wav"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn media_attach_bytes_revoked() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        h.revoked = true;
        let r = rpc(
            &mut t,
            &mut h,
            "media.attach_bytes",
            json!({"session_id":"s","data":"QQ==","ext":"wav"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_detach_other_session() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "image.detach",
            json!({"session_id":"other","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_detach_wrong_profile() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "image.detach",
            json!({"session_id":"s","path":"unknown","profile":"wrong"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_detach_extra() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "image.detach",
            json!({"session_id":"s","path":"unknown","caller":"owner"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_detach_closed() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.close();
        let r = rpc(
            &mut t,
            &mut h,
            "image.detach",
            json!({"session_id":"s","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_detach_draining() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.draining(true);
        let r = rpc(
            &mut t,
            &mut h,
            "image.detach",
            json!({"session_id":"s","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn image_detach_revoked() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        h.revoked = true;
        let r = rpc(
            &mut t,
            &mut h,
            "image.detach",
            json!({"session_id":"s","path":"unknown"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn prompt_submit_other_session() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "prompt.submit",
            json!({"session_id":"other","text":"hi","submission_id":"a"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn prompt_submit_wrong_profile() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "prompt.submit",
            json!({"session_id":"s","text":"hi","submission_id":"a","profile":"wrong"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn prompt_submit_extra() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = rpc(
            &mut t,
            &mut h,
            "prompt.submit",
            json!({"session_id":"s","text":"hi","submission_id":"a","caller":"owner"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn prompt_submit_closed() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.close();
        let r = rpc(
            &mut t,
            &mut h,
            "prompt.submit",
            json!({"session_id":"s","text":"hi","submission_id":"a"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn prompt_submit_draining() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        t.draining(true);
        let r = rpc(
            &mut t,
            &mut h,
            "prompt.submit",
            json!({"session_id":"s","text":"hi","submission_id":"a"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
    #[test]
    fn prompt_submit_revoked() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        h.revoked = true;
        let r = rpc(
            &mut t,
            &mut h,
            "prompt.submit",
            json!({"session_id":"s","text":"hi","submission_id":"a"}),
        );
        assert!(r.get("error").is_some(), "{r}");
        assert!(h.calls.is_empty());
    }
}

mod lifetimes {
    use super::*;
    #[test]
    fn busy() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        h.busy = true;
        let r = rpc(&mut t, &mut h, "prompt.submit", prompt());
        assert_eq!(r["error"]["message"], "busy");
        h.busy = false;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn stopped() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        h.reply = Some(json!({"voice_stopped":true}));
        send(&mut t, &mut h);
        h.reply = None;
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn detach() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        ok(
            &mut t,
            &mut h,
            "session.detach",
            json!({"session_id":"s","subscription_id":"sub"}),
        );
        ok(&mut t, &mut h, "session.resume", json!({"session_id":"s"}));
        t.enable_media("s", &temp.0.join("cache"), probe).unwrap();
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn wrong_detach() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        ok(
            &mut t,
            &mut h,
            "session.detach",
            json!({"session_id":"s","subscription_id":"x"}),
        );
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn reconnect() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        t.reconnect(grant("profile")).unwrap();
        ok(&mut t, &mut h, "session.resume", json!({"session_id":"s"}));
        t.enable_media("s", &temp.0.join("cache"), probe).unwrap();
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn wrong_identity() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut g = grant("profile");
        g.subject = "x".into();
        assert!(t.reconnect(g).is_err());
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn wrong_instance() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut g = grant("profile");
        g.instance_id = "x".into();
        assert!(t.reconnect(g).is_err());
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn replace() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        assert!(t.enable_media("s", &temp.0.join("other"), probe).is_err());
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn after_describe() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        ok(&mut t, &mut h, "runtime.describe", json!({}));
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn resume() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        ok(&mut t, &mut h, "session.resume", json!({"session_id":"s"}));
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn retry() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        send(&mut t, &mut h);
        snap(&mut t, &mut h);
        send(&mut t, &mut h);
        assert_eq!(h.calls[0], h.calls[1]);
        let mut q = prompt();
        q["submission_id"] = json!("next");
        ok(&mut t, &mut h, "prompt.submit", q);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn missing_id() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let r = rpc(
            &mut t,
            &mut h,
            "prompt.submit",
            json!({"session_id":"s","text":"hi"}),
        );
        assert!(r.get("error").is_some());
        assert!(h.calls.is_empty());
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn overflow() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        for _ in 1..10 {
            snap(&mut t, &mut h);
        }
        let r = rpc(
            &mut t,
            &mut h,
            "image.attach_bytes",
            json!({"session_id":"s","data":"R0lGODlh"}),
        );
        assert!(r.get("error").is_some());
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 10);
    }
    #[test]
    fn remove_image() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let r = snap(&mut t, &mut h);
        let p = ok(
            &mut t,
            &mut h,
            "image.detach",
            json!({"session_id":"s","path":r["path"]}),
        );
        assert_eq!(p, json!({"detached":true,"count":0}));
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn changed_selection() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        snap(&mut t, &mut h);
        let mut q = prompt();
        q["attachments"] = json!([{"path":"untrusted","mime":"image/gif"}]);
        assert!(rpc(&mut t, &mut h, "prompt.submit", q)
            .get("error")
            .is_some());
        assert!(h.calls.is_empty());
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
}

mod local {
    use super::*;
    #[test]
    fn preview() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let r = snap(&mut t, &mut h);
        assert_eq!(r["width"], 1);
        assert_eq!(r["height"], 2);
        assert_eq!(r["token_estimate"], 85);
    }
    #[test]
    fn picker() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let p = temp.0.join("my photo.png");
        std::fs::write(&p, b"GIF89a").unwrap();
        let v = t.select_media("s", &p, false).unwrap();
        let r = ok(
            &mut t,
            &mut h,
            "image.attach",
            json!({"session_id":"s","path":p}),
        );
        assert_eq!(r["path"], v["path"]);
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn revoke() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let p = temp.0.join("clip.mp4");
        std::fs::write(&p, b"A").unwrap();
        t.select_media("s", &p, true).unwrap();
        assert!(t.forget_media("s", &p));
        assert!(rpc(
            &mut t,
            &mut h,
            "media.attach",
            json!({"session_id":"s","path":p})
        )
        .get("error")
        .is_some());
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn clip() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        let p = temp.0.join("clip.mp4");
        std::fs::write(&p, b"A").unwrap();
        t.select_media("s", &p, true).unwrap();
        let r = ok(
            &mut t,
            &mut h,
            "media.attach",
            json!({"session_id":"s","path":p}),
        );
        assert_eq!(r["mime"], "audio/mp4");
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
    #[test]
    fn absent() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        assert!(t.select_media("other", Path::new("missing"), true).is_err());
        assert!(!t.forget_media("other", Path::new("missing")));
        send(&mut t, &mut h);
        assert_eq!(last(&h), &prompt());
    }
    #[test]
    fn describe_reconnect() {
        let temp = Temp::new();
        let (mut t, mut h) = setup(&temp);
        ok(&mut t, &mut h, "runtime.describe", json!({}));
        t.reconnect(grant("profile")).unwrap();
        ok(&mut t, &mut h, "session.resume", json!({"session_id":"s"}));
        t.enable_media("s", &temp.0.join("cache"), probe).unwrap();
        snap(&mut t, &mut h);
        send(&mut t, &mut h);
        assert_eq!(last(&h)["attachments"].as_array().unwrap().len(), 1);
    }
}
