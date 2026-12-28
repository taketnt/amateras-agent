use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpStream,
    process::{Child, Command, Stdio},
    time::Duration,
};
struct Server(Child, String, std::path::PathBuf);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
        let _ = std::fs::remove_dir_all(&self.2);
    }
}
impl Server {
    fn start() -> Self {
        static ID: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "runs-{}-{}",
            std::process::id(),
            ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir(&path).unwrap();
        Self::launch(path, "local-test")
    }
    fn launch(path: std::path::PathBuf, key: &str) -> Self {
        Self::configured(path, key, "{}", false)
    }
    fn configured(path: std::path::PathBuf, key: &str, policy: &str, remember: bool) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_amateras"))
            .args(["gateway", "0"])
            .env_clear()
            .env("AMATERAS_HOME", &path)
            .env("AMATERAS_API_SERVER_KEY", key)
            .env("AMATERAS_TOOL_POLICY", policy)
            .env(
                "AMATERAS_REMEMBER_APPROVALS",
                if remember { "1" } else { "0" },
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        Self(
            child,
            line.trim()
                .strip_prefix("Listening on http://")
                .unwrap()
                .to_string(),
            path,
        )
    }
    fn request(&self, path: &str, headers: &str, data: &str) -> (u16, String, String) {
        let mut socket = TcpStream::connect(&self.1).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let method = if data.is_empty() { "GET" } else { "POST" };
        write!(socket,"{method} {path} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n{headers}Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{data}",self.1,data.len()).unwrap();
        let mut response = String::new();
        socket.read_to_string(&mut response).unwrap();
        let (head, body) = response.split_once("\r\n\r\n").unwrap();
        (
            head.split_whitespace().nth(1).unwrap().parse().unwrap(),
            head.to_lowercase(),
            body.to_string(),
        )
    }
}
const AUTH: &str = "Authorization: Bearer local-test\r\n";
#[test]
fn requires_a_key_and_rejects_invalid_requests() {
    assert!(!Command::new(env!("CARGO_BIN_EXE_amateras"))
        .args(["gateway", "0"])
        .env_clear()
        .output()
        .unwrap()
        .status
        .success());
    let server = Server::start();
    for h in [
        "",
        "Authorization: Bearer incorrect\r\n",
        "Authorization: Bearer local-test\r\nAuthorization: Bearer wrong\r\n",
    ] {
        assert_eq!(server.request("/v1/runs", h, r#"{"input":"hi"}"#).0, 401);
    }
    assert_eq!(server.request("/v1/runs/nope", AUTH, "").0, 404);
    for data in [
        "{",
        "{}",
        r#"{"input":"","x":1}"#,
        r#"{"input":"hi","session_id":"ignored"}"#,
    ] {
        assert_eq!(server.request("/v1/runs", AUTH, data).0, 400);
    }
}
#[test]
fn admission_replay_and_events() {
    let mut server = Server::start();
    let headers = format!("{AUTH}Idempotency-Key: demo\r\n");
    let data = r#"{"input":"確認"}"#;
    let (code, _, body) = server.request("/v1/runs", &headers, data);
    assert_eq!(code, 202);
    let id = serde_json::from_str::<serde_json::Value>(&body).unwrap()["run_id"]
        .as_str()
        .unwrap()
        .to_string();
    let path = format!("/v1/runs/{id}");
    let events = format!("{path}/events");
    assert_eq!(server.request(&path, "", "").0, 401);
    assert_eq!(server.request(&events, "", "").0, 401);
    assert!(server.request(&path, AUTH, "").2.contains("running"));
    let replay = server.request("/v1/runs", &headers, data);
    assert!(replay.1.contains("idempotency-replayed: true") && replay.2.contains(&id));
    assert_eq!(
        server
            .request("/v1/runs", &headers, r#"{"input":"changed"}"#)
            .0,
        409
    );
    assert_eq!(server.request("/v1/runs", AUTH, data).0, 429);
    writeln!(
        server.0.stdin.as_mut().unwrap(),
        "{}",
        serde_json::json!({"role":"assistant","content":"確認済み"})
    )
    .unwrap();
    let (code, head, frame) = server.request(&events, AUTH, "");
    assert_eq!(code, 200);
    assert!(head.contains("text/event-stream"));
    assert!(
        frame.starts_with("id: 0\ndata: ")
            && frame.contains("run.completed")
            && frame.contains("確認済み")
    );
    let server = server.restart("local-test");
    let replay = server.request("/v1/runs", &headers, data);
    assert!(replay.2.contains("completed") && replay.2.contains(&id));
    assert!(server.request(&path, AUTH, "").2.contains("確認済み"));
    assert!(server
        .request(&events, &format!("{AUTH}Last-Event-ID: 0\r\n"), "")
        .2
        .is_empty());
    assert!(server
        .request(&format!("{events}?last_seq=0"), AUTH, "")
        .2
        .is_empty());
}

impl Server {
    fn restart(self, key: &str) -> Self {
        let mut old = self;
        old.0.kill().unwrap();
        old.0.wait().unwrap();
        Self::launch(std::mem::take(&mut old.2), key)
    }
}
#[test]
fn restart_respects_ownership_and_never_repeats_an_unsettled_turn() {
    let server = Server::start();
    let headers = format!("{AUTH}Idempotency-Key: restart\r\n");
    let body = r#"{"input":"private-request-987"}"#;
    let (_, _, accepted) = server.request("/v1/runs", &headers, body);
    let run = serde_json::from_str::<serde_json::Value>(&accepted).unwrap();
    let path = format!("/v1/runs/{}", run["run_id"].as_str().unwrap());
    let other = Command::new(env!("CARGO_BIN_EXE_amateras"))
        .args(["gateway", "0"])
        .env_clear()
        .env("AMATERAS_API_SERVER_KEY", "test")
        .env("AMATERAS_HOME", &server.2)
        .output()
        .unwrap();
    assert!(!other.status.success());
    let server = server.restart("second-key");
    assert_eq!(
        server
            .request(&path, "Authorization: Bearer second-key\r\n", "")
            .0,
        404
    );
    let server = server.restart("local-test");
    let replay = server.request("/v1/runs", &headers, body);
    assert_eq!(replay.0, 202);
    assert!(replay.1.contains("idempotency-replayed: true"));
    assert!(replay.2.contains("interrupted"));
    assert!(server.request(&path, AUTH, "").2.contains("interrupted"));
    let raw = std::fs::read(server.2.join("runs_idempotency.db")).unwrap();
    for text in ["private-request-987", "local-test"] {
        assert!(!raw.windows(text.len()).any(|w| w == text.as_bytes()));
    }
}

use serde_json::{json, Value};
const ASK: &str = r#"{"todo_list":"ask"}"#;
impl Server {
    fn policy(self, key: &str, policy: &str, remember: bool) -> Self {
        let mut old = self;
        old.0.kill().unwrap();
        old.0.wait().unwrap();
        Self::configured(std::mem::take(&mut old.2), key, policy, remember)
    }
    fn submit(&mut self, auth: &str, times: usize) -> String {
        let (code, _, body) = self.request("/v1/runs", auth, r#"{"input":"tasks"}"#);
        assert_eq!(code, 202, "{body}");
        let id = serde_json::from_str::<Value>(&body).unwrap()["run_id"]
            .as_str()
            .unwrap()
            .to_owned();
        let calls:Vec<_>=(0..times).map(|i|json!({"type":"function","id":i.to_string(),"function":{"name":"todo","arguments":json!({"todos":[{"id":"1","content":"private-marker"}]}).to_string()}})).collect();
        let stdin = self.0.stdin.as_mut().unwrap();
        writeln!(stdin, "{}", json!({"role":"assistant","tool_calls":calls})).unwrap();
        writeln!(
            stdin,
            "{}",
            json!({"role":"assistant","content":"finished"})
        )
        .unwrap();
        format!("/v1/runs/{id}")
    }
    fn event(&self, path: &str, auth: &str, after: i64) -> Value {
        let (status, _, s) = self.request(&format!("{path}/events?last_seq={after}"), auth, "");
        assert_eq!(status, 200);
        let raw = s
            .lines()
            .find_map(|s| s.strip_prefix("data: "))
            .unwrap_or_else(|| panic!("missing SSE data: {s}"));
        serde_json::from_str(raw).unwrap()
    }
    fn answer(&self, path: &str, auth: &str, event: &Value, choice: &str) -> u16 {
        self.request(
            &format!("{path}/approval"),
            auth,
            &json!({"choice":choice,"request_id":event["request_id"]}).to_string(),
        )
        .0
    }
    fn results(&mut self) -> Vec<Value> {
        let mut lines = BufReader::new(self.0.stdout.as_mut().unwrap()).lines();
        let _first = lines.next().unwrap().unwrap();
        let follow: Value = serde_json::from_str(&lines.next().unwrap().unwrap()).unwrap();
        follow["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] == "tool")
            .map(|m| serde_json::from_str(m["content"].as_str().unwrap()).unwrap())
            .collect()
    }
}

#[test]
fn approval_is_bound_to_one_pending_call() {
    let mut s = Server::start().policy("local-test", ASK, false);
    let p = s.submit(AUTH, 3);
    let a = s.event(&p, AUTH, -1);
    assert_eq!(a["event"], "approval.request");
    assert_eq!(a["choices"], json!(["once", "session", "deny"]));
    assert!(!a.to_string().contains("private-marker"));
    let snapshot: Value = serde_json::from_str(&s.request(&p, AUTH, "").2).unwrap();
    assert_eq!(snapshot["status"], "waiting_for_approval");
    assert_eq!(snapshot["approval"], a);
    assert_eq!(s.request("/v1/runs", AUTH, r#"{"input":"other"}"#).0, 429);
    assert_eq!(s.answer(&p, "", &a, "once"), 401);
    assert_eq!(s.answer(&p, AUTH, &a, "always"), 400);
    assert_eq!(s.answer(&p, AUTH, &json!({}), "once"), 400);
    assert_eq!(s.answer(&p, AUTH, &a, "once"), 200);
    let b = s.event(&p, AUTH, 0);
    assert_ne!(b["request_id"], a["request_id"]);
    assert_eq!(s.answer(&p, AUTH, &a, "once"), 409);
    assert_eq!(s.answer(&p, AUTH, &b, "session"), 200);
    assert_eq!(s.event(&p, AUTH, 1)["event"], "run.completed");
    assert_eq!(s.answer(&p, AUTH, &b, "session"), 409);
    let outcomes = s.results();
    assert_eq!(outcomes.len(), 3);
    assert!(outcomes.iter().all(|v| v.get("error").is_none()));
    let p = s.submit(AUTH, 1);
    let a = s.event(&p, AUTH, -1);
    assert_eq!(s.answer(&p, AUTH, &a, "deny"), 200);
    assert_eq!(s.event(&p, AUTH, 0)["event"], "run.completed");
    assert_eq!(s.results()[0]["error"], "approval refused");
}

#[test]
fn remembered_approval_respects_key_and_current_policy() {
    let mut s = Server::start().policy("local-test", ASK, true);
    let p = s.submit(AUTH, 1);
    let a = s.event(&p, AUTH, -1);
    assert_eq!(s.answer(&p, AUTH, &a, "always"), 200);
    assert_eq!(s.event(&p, AUTH, 0)["event"], "run.completed");
    let mut s = s.policy("local-test", ASK, true);
    let p = s.submit(AUTH, 1);
    assert_eq!(s.event(&p, AUTH, -1)["event"], "run.completed");
    assert!(s.results()[0].get("error").is_none());
    let mut s = s.policy("local-test", r#"{"todo":"deny"}"#, true);
    let p = s.submit(AUTH, 1);
    assert_eq!(s.event(&p, AUTH, -1)["event"], "run.completed");
    assert_eq!(s.results()[0]["error"], "tool denied by policy");
    let auth = "Authorization: Bearer second\r\n";
    let mut s = s.policy("second", ASK, true);
    let p = s.submit(auth, 1);
    let a = s.event(&p, auth, -1);
    assert_eq!(a["event"], "approval.request");
    let s = s.policy("second", ASK, true);
    assert_eq!(s.answer(&p, auth, &a, "once"), 409);
    assert!(s.request(&p, auth, "").2.contains("interrupted"));
}

#[test]
fn invalid_local_policy_rejects_startup() {
    let s = Server::start();
    let result = Command::new(env!("CARGO_BIN_EXE_amateras"))
        .args(["gateway", "0"])
        .env_clear()
        .env("AMATERAS_API_SERVER_KEY", "test")
        .env("AMATERAS_HOME", &s.2)
        .env("AMATERAS_TOOL_POLICY", r#"{"todo":"invalid"}"#)
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("invalid tool policy"));
}
