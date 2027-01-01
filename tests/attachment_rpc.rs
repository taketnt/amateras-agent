#[path = "transfer/temp.rs"]
mod temp;
use amateras_agent::{
    gateway::{
        runtime_bootstrap::Grant,
        session_controls::{AuthorityConnection, ControlResult},
    },
    hermes_cli::{
        dashboard_auth::base::{Principal, Source},
        web_routers::uploads::Uploads,
        web_server_app::{App, Request},
    },
    tui_gateway::{
        contracts::base::PROTOCOL, method_ctx::Handler, prompt_attachments::*,
        session_transports::Transport,
    },
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};
use temp::Temp;

fn transport(scope: &str) -> Transport {
    let grant = Grant {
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
    };
    Transport::new(grant, "epoch", 1, json!({"sources":[],"parameters":[]})).unwrap()
}
#[derive(Default)]
struct Owner {
    revoked: bool,
    calls: usize,
}
impl Handler for Owner {
    fn owns(&self, _: &AuthorityConnection, sid: &str) -> bool {
        !self.revoked && sid == "s"
    }
    fn accepts(&self, _: &AuthorityConnection, method: &str) -> bool {
        method == "projects.list"
    }
    fn call(&mut self, _: &AuthorityConnection, name: &str, _: &Value) -> ControlResult {
        self.calls += 1;
        if name == "session.resume" {
            return Ok(
                json!({"session_id":"s","stored_session_id":"s","messages":[],"message_count":0,"running":false,"authority_epoch":1,"replay_epoch":"epoch","last_sequence":0,"subscription_id":"sub","revision":1,"execution_generation":0,"pending":[],"prompts":[],"info":{"desktop_protocol":PROTOCOL}}),
            );
        }
        Ok(json!({}))
    }
}
fn req(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":7,"method":method,"params":params})
}
fn scope(files: &SessionFiles) -> AttachmentScope<'_> {
    AttachmentScope {
        session: "s",
        profile: "work",
        files,
        installation: "install",
        siblings: &[],
        picked: Default::default(),
        moving_workspace: false,
    }
}
fn dispatch(host: &mut WithAttachments<'_, Owner>, grant: &str, p: Value) -> Value {
    let mut t = transport(grant);
    let resumed = t.dispatch(host, &req("session.resume", json!({"session_id":"s"})));
    assert_eq!(resumed["result"]["session_id"], "s", "{resumed}");
    t.dispatch(host, &req("file.attach", p))
}
fn upload(home: &Path) -> Value {
    let host = Uploads {
        profiles: [("work".into(), home.to_owned())].into(),
        default_profile: "work",
        install_id: Some("install"),
        writable: true,
        images: &(),
        streams: &(),
    };
    let app = App::new("https://app.example", "", 65536, "webapp").unwrap();
    let p = Principal {
        user: "owner".into(),
        provider: "local".into(),
        source: Source::Session,
        local_owner: true,
        profile: Some("work".into()),
    };
    let raw=b"--xyz\r\nContent-Disposition: form-data; name=\"file\"; filename=\"receipt.txt\"\r\n\r\ncontent\r\n--xyz--\r\n";
    app.dispatch(
        Request {
            method: "POST",
            target: "/api/chat/file-upload",
            host: "app.example",
            origin: Some("https://app.example"),
            length: None,
            content_type: Some("multipart/form-data;boundary=xyz"),
            principal: Some(&p),
        },
        &raw[..],
        &host,
    )
    .unwrap()["staged_upload"]
        .take()
}
fn body(d: Value) -> Value {
    json!({"session_id":"s","staged_upload":d})
}
fn verify(response: &Value) -> PathBuf {
    assert!(response.get("error").is_none(), "{response}");
    assert_eq!(response["id"], 7);
    let r = &response["result"];
    assert_eq!(r["attached"], true);
    let path = PathBuf::from(r["path"].as_str().unwrap());
    assert_eq!(r["name"], path.file_name().unwrap().to_str().unwrap());
    assert_eq!(
        r["ref_text"],
        format!(
            "@file:{}",
            format_ref_value(r["ref_path"].as_str().unwrap())
        )
    );
    path
}
fn denied(response: Value) {
    assert_eq!(response["error"]["code"], 4001, "{response}");
    assert!(response.get("result").is_none())
}

mod wire {
    use super::*;
    #[test]
    fn receipt() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let d = upload(&t.0);
        let r = dispatch(&mut h, "profile", body(d.clone()));
        let p = verify(&r);
        assert!(p.starts_with(t.0.join("attachments")));
        assert_eq!(r["result"]["uploaded"], true);
        fs::remove_file(d["path"].as_str().unwrap()).unwrap();
        assert_eq!(fs::read(p).unwrap(), b"content");
        assert_eq!(h.host.calls, 1)
    }
    #[test]
    fn cross() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let other = Temp::new();
        let homes = [other.0.clone()];
        h.scope.siblings = &homes;
        let r = dispatch(&mut h, "host", body(upload(&other.0)));
        let p = verify(&r);
        assert!(p.starts_with(t.0.join("attachments")));
        assert_eq!(fs::read(p).unwrap(), b"content")
    }
    #[test]
    fn foreign() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let other = Temp::new();
        denied(dispatch(&mut h, "host", body(upload(&other.0))));
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn limited() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let other = Temp::new();
        h.scope.siblings = std::slice::from_ref(&other.0);
        denied(dispatch(&mut h, "profile", body(upload(&other.0))))
    }
    #[test]
    fn denied_install() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let mut d = upload(&t.0);
        d["install_id"] = json!("other");
        denied(dispatch(&mut h, "profile", body(d)))
    }
    #[test]
    fn missing() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let d = upload(&t.0);
        fs::remove_file(d["path"].as_str().unwrap()).unwrap();
        let mut p = body(d);
        p["data_url"] = json!("YWJj");
        denied(dispatch(&mut h, "profile", p));
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn conflict() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let mut p = body(upload(&t.0));
        p["path"] = json!("other");
        p["data_url"] = json!("YQ==");
        let r = dispatch(&mut h, "profile", p);
        assert_eq!(fs::read(verify(&r)).unwrap(), b"content")
    }
    #[test]
    fn unsubscribed() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let mut link = transport("profile");
        denied(link.dispatch(&mut h, &req("file.attach", body(upload(&t.0)))));
        assert_eq!(h.host.calls, 0)
    }
    #[test]
    fn revoked() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let mut link = transport("profile");
        link.dispatch(&mut h, &req("session.resume", json!({"session_id":"s"})));
        h.host.revoked = true;
        denied(link.dispatch(&mut h, &req("file.attach", body(upload(&t.0)))))
    }
    #[test]
    fn session() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        h.scope.session = "other";
        denied(dispatch(&mut h, "profile", body(upload(&t.0))))
    }
    #[test]
    fn inline_bytes() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let r = dispatch(
            &mut h,
            "profile",
            json!({"session_id":"s","name":"my note.txt","data_url":"data:text/plain;base64,YQ=="}),
        );
        assert_eq!(fs::read(verify(&r)).unwrap(), b"a");
        assert_eq!(r["result"]["ref_path"], "attachments/my note.txt");
        assert_eq!(r["result"]["uploaded"], true)
    }
    #[test]
    fn messaging() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        h.scope.moving_workspace = true;
        let r = dispatch(&mut h, "profile", body(upload(&t.0)));
        verify(&r);
        assert_eq!(r["result"]["ref_path"], r["result"]["path"])
    }
    #[test]
    fn selected() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let file = t.0.join("my file");
        fs::write(&file, b"chosen").unwrap();
        h.scope.picked.insert("pick".into(), file.clone());
        let r = dispatch(&mut h, "profile", json!({"session_id":"s","path":"pick"}));
        assert_eq!(verify(&r), file);
        assert_eq!(r["result"]["uploaded"], false);
        assert_eq!(r["result"]["ref_path"], "my file")
    }
    #[test]
    fn unselected() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let file = t.0.join("private");
        fs::write(&file, b"no").unwrap();
        denied(dispatch(
            &mut h,
            "profile",
            json!({"session_id":"s","path":file}),
        ))
    }
    #[test]
    fn fallback() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        let file = t.0.join("remote");
        let r = dispatch(
            &mut h,
            "profile",
            json!({"session_id":"s","path":file,"data_url":"Yg=="}),
        );
        assert_eq!(fs::read(verify(&r)).unwrap(), b"b");
        assert_eq!(r["result"]["name"], "remote")
    }
    #[test]
    fn missing_pick() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        h.scope.picked.insert("a".into(), t.0.join("gone"));
        let r = dispatch(
            &mut h,
            "profile",
            json!({"session_id":"s","path":"a","data_url":"Yg=="}),
        );
        assert_eq!(fs::read(verify(&r)).unwrap(), b"b")
    }
    #[test]
    fn empty() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        denied(dispatch(&mut h, "profile", json!({})));
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn no_data() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        denied(dispatch(&mut h, "profile", json!({"session_id":"s"})));
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn other_session() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        denied(dispatch(
            &mut h,
            "profile",
            json!({"session_id":"x","data_url":"YQ=="}),
        ));
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn profile() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        denied(dispatch(
            &mut h,
            "profile",
            json!({"session_id":"s","profile":"other","data_url":"YQ=="}),
        ));
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn bad_receipt() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        denied(dispatch(
            &mut h,
            "profile",
            json!({"session_id":"s","staged_upload":"bad"}),
        ));
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn partial() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        denied(dispatch(
            &mut h,
            "profile",
            json!({"session_id":"s","staged_upload":{"path":"file"}}),
        ));
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn bad_type() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        denied(dispatch(
            &mut h,
            "profile",
            json!({"session_id":"s","path":1}),
        ));
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn bad_params() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        denied(dispatch(
            &mut h,
            "profile",
            json!({"session_id":"s","cwd":"new","data_url":"YQ=="}),
        ));
        assert!(!t.0.join("attachments").exists())
    }
    #[test]
    fn encoding() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let mut owner = Owner::default();
        let mut h = WithAttachments {
            host: &mut owner,
            scope: scope(&files),
        };
        denied(dispatch(
            &mut h,
            "profile",
            json!({"session_id":"s","data_url":"broken"}),
        ));
        assert!(!t.0.join("attachments").exists())
    }
}

fn actor(caps: Value) -> AuthorityConnection {
    let mut a = AuthorityConnection::new(
        "work",
        "i",
        &json!({"user_id":"owner","capabilities":caps}),
        false,
    )
    .unwrap();
    a.attach("s", 0, |_, _, _| true).unwrap();
    a
}
fn data() -> Value {
    json!({"session_id":"s","data_url":"YQ==","name":"note"})
}

mod permissions {
    use super::*;
    #[test]
    fn no_submit() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let scope = scope(&files);
        let a = actor(json!(["session:read"]));
        assert_eq!(
            scope.attach(&a, &data()).unwrap_err().reason,
            "permission_denied"
        )
    }
    #[test]
    fn draining() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let scope = scope(&files);
        let mut a = actor(json!(["session:read", "session:submit"]));
        a.draining = true;
        assert_eq!(
            scope.attach(&a, &data()).unwrap_err().reason,
            "runtime_draining"
        )
    }
    #[test]
    fn detached() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let scope = scope(&files);
        let mut a = actor(json!(["session:read", "session:submit"]));
        a.detach("s");
        assert_eq!(
            scope.attach(&a, &data()).unwrap_err().reason,
            "permission_denied"
        )
    }
    #[test]
    fn bad_actor() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let scope = scope(&files);
        let a = actor(json!(["session:read", "session:submit"]));
        let mut other = scope;
        other.profile = "other";
        assert_eq!(
            other.attach(&a, &data()).unwrap_err().reason,
            "permission_denied"
        )
    }
    #[test]
    fn empty() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let scope = scope(&files);
        let a = actor(json!(["session:read", "session:submit"]));
        assert_eq!(
            scope
                .attach(&a, &json!({"session_id":"s"}))
                .unwrap_err()
                .reason,
            "invalid_params"
        )
    }
    #[test]
    fn submit() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let scope = scope(&files);
        let a = actor(json!(["session:read", "session:submit"]));
        let r = scope.attach(&a, &data()).unwrap();
        assert_eq!(r["ref_text"], "@file:attachments/note")
    }
    #[test]
    fn storage() {
        let t = Temp::new();
        let files = SessionFiles::new(&t.0, &t.0).unwrap();
        let scope = scope(&files);
        let a = actor(json!(["session:read", "session:submit"]));
        fs::write(t.0.join("attachments"), b"blocked").unwrap();
        assert_eq!(
            scope.attach(&a, &data()).unwrap_err().reason,
            "permission_denied"
        )
    }
}
