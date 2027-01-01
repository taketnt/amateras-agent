#[path = "transfer/branch_client.rs"]
pub mod client;
#[path = "transfer/profile_editor.rs"]
pub mod editor;
#[path = "transfer/branches.rs"]
pub mod fixture;
#[path = "transfer/profile_creation.rs"]
pub mod support;
use fixture::{json, Value};
use support::*;

struct Bridge {
    panel: Panel,
    discovery: GatewayDiscovery,
    req: ProfileCreateRequest,
    allowed: bool,
    calls: usize,
    aliases: usize,
    mutate: fn(&mut Value),
    error: Option<RpcFailure>,
    alias_error: bool,
}
impl LocalGateway for Bridge {
    fn authorized(&self, instance: &str, _: &ProfileCreateRequest) -> bool {
        self.allowed && instance == "inst"
    }
    fn profile_exists(&self, path: &Path) -> bool {
        path.exists()
    }
    fn rpc(
        &mut self,
        instance: &str,
        method: &str,
        args: &Value,
        timeout: u64,
    ) -> Result<Value, RpcFailure> {
        assert_eq!(instance, "inst");
        assert_eq!(method, "profiles.create");
        assert_eq!(timeout, 300);
        for key in ["report", "no_alias"] {
            assert_eq!(args[key], true);
        }
        for key in ["share_auth", "mirror_credentials"] {
            assert_eq!(args[key], false);
        }
        self.calls += 1;
        if let Some(e) = self.error.take() {
            return Err(e);
        }
        let mut reply = self.panel.send(args.clone());
        (self.mutate)(&mut reply);
        RpcFailure::decode_reply(&reply, &json!(8))
    }
    fn alias(&mut self, name: &str) -> Result<(Option<PathBuf>, Option<String>), &'static str> {
        assert_eq!(name, "bot");
        assert!(self.panel.path().is_dir());
        self.aliases += 1;
        if self.alias_error {
            Err("SECRET")
        } else {
            Ok((None, None))
        }
    }
}
fn bridge() -> Bridge {
    let endpoint = Endpoint {
        profile_id: "work".into(),
        instance_id: "inst".into(),
        authority_epoch: 4,
        runtime_protocol: 1,
        api_origin: "http://127.0.0.1:1234".into(),
        supervisor: "local".into(),
        capabilities: Default::default(),
        control_home: None,
        code_sha: None,
        sessions_only: false,
    };
    let discovery = GatewayDiscovery {
        state: "ready".into(),
        reason_code: String::new(),
        detail: String::new(),
        endpoint: Some(endpoint),
    };
    Bridge {
        panel: panel(),
        discovery,
        req: create_request(&json!({"profile_name":"bot"})).unwrap(),
        allowed: true,
        calls: 0,
        aliases: 0,
        mutate: |_| {},
        error: None,
        alias_error: false,
    }
}
impl Bridge {
    fn run(&mut self) -> Result<Option<Value>, &'static str> {
        let root = self.panel.app.dir.clone();
        let req = std::mem::replace(
            &mut self.req,
            create_request(&json!({"profile_name":"bot"})).unwrap(),
        );
        let discovery = std::mem::take(&mut self.discovery);
        let result =
            create_through_gateway(self, &discovery, &root, &req).map(|r| r.map(|r| r.to_wire()));
        self.discovery = discovery;
        self.req = req;
        result
    }
}
#[test]
fn roundtrip() {
    let mut b = bridge();
    let r = b.run().unwrap().unwrap();
    assert_eq!(r["path"], b.panel.path().to_str().unwrap());
    assert_eq!(r["mirrored"]["model_inherited"], true);
    assert_eq!(b.panel.backend.aliases, 0);
    assert_eq!(b.aliases, 1);
    assert_eq!(b.calls, 1);
}
#[test]
fn clone_request() {
    let mut b = bridge();
    b.req = create_request(
        &json!({"profile_name":"bot","clone_from":"base","no_skills":true,"no_alias":true}),
    )
    .unwrap();
    let r = b.run().unwrap().unwrap();
    assert_eq!(r["source_label"], "base");
    assert_eq!(r["skills_opted_out"], true);
    assert_eq!(b.aliases, 0);
}
#[test]
fn alias_error() {
    let mut b = bridge();
    b.alias_error = true;
    assert_eq!(
        b.run().unwrap().unwrap()["warnings"],
        json!(["alias wrapper failed"])
    );
    assert_eq!(b.calls, 1);
}
#[test]
fn collision() {
    let mut b = bridge();
    b.run().unwrap();
    assert_eq!(b.run(), Err("profile exists"));
    assert_eq!(b.panel.backend.created.len(), 1);
    assert_eq!(b.aliases, 1);
}
#[test]
fn missing_source() {
    let mut b = bridge();
    b.panel.backend.missing = true;
    assert_eq!(b.run(), Err("source unavailable"));
}
#[test]
fn reserved() {
    let mut b = bridge();
    b.req.name = "sudo".into();
    assert_eq!(b.run(), Err("invalid create request"));
}
#[test]
fn mismatched_source() {
    let mut b = bridge();
    b.panel.backend.mismatch = true;
    assert_eq!(b.run(), Err("profile unavailable"));
}
#[test]
fn no_endpoint() {
    let mut b = bridge();
    b.discovery.endpoint = None;
    assert_eq!(b.run(), Ok(None));
    assert_eq!(b.calls, 0);
}
#[test]
fn no_permission() {
    let mut b = bridge();
    b.allowed = false;
    assert!(b.run().is_err());
    assert_eq!(b.calls, 0);
}
#[test]
fn wrong_instance() {
    let mut b = bridge();
    b.discovery.endpoint.as_mut().unwrap().instance_id = "other".into();
    assert!(b.run().is_err());
    assert_eq!(b.calls, 0);
}
#[test]
fn local_only() {
    for i in 0..3 {
        let mut b = bridge();
        match i {
            0 => b.req.keep_skills.push("x".into()),
            1 => b.req.mcp_servers.push(json!({})),
            _ => {
                b.req.provider = "anthropic".into();
                b.req.model = "x".into();
            }
        }
        assert!(b.run().is_err());
        assert_eq!(b.calls, 0);
    }
}
#[test]
fn before_execution() {
    for e in [
        RpcFailure::NotSent,
        RpcFailure::Refusal(-32601, "unknown_method".into()),
        RpcFailure::Refusal(4001, "runtime_draining".into()),
    ] {
        let mut b = bridge();
        b.error = Some(e);
        assert_eq!(b.run(), Ok(None));
        assert!(!b.panel.path().exists());
    }
}
#[test]
fn unknown_failure() {
    let mut b = bridge();
    b.error = Some(RpcFailure::Refusal(5062, "FileExistsError".into()));
    assert!(b.run().unwrap_err().contains("uncertain"));
}
#[test]
fn lost_publication() {
    let mut b = bridge();
    b.panel.backend.lost = true;
    assert!(b.run().unwrap_err().contains("uncertain"));
    assert_eq!(b.calls, 1);
    assert!(b.panel.path().exists());
    assert_eq!(b.aliases, 0);
}
#[test]
fn gateway_warning() {
    let mut b = bridge();
    b.mutate = |r| r["result"]["receipt"]["warnings"] = json!(["SECRET"]);
    let r = b.run().unwrap().unwrap();
    assert!(!r.to_string().contains("SECRET"));
    assert_eq!(r["warnings"].as_array().unwrap().len(), 1);
}
fn corrupt(mutate: fn(&mut Value)) {
    let mut b = bridge();
    b.mutate = mutate;
    assert!(b.run().unwrap_err().contains("uncertain"));
    assert_eq!(b.calls, 1);
    assert_eq!(b.aliases, 0);
    assert!(b.panel.path().exists());
}
#[test]
fn wrong_id() {
    corrupt(|r| r["id"] = json!(9));
}
#[test]
fn ambiguous() {
    corrupt(|r| r["error"] = json!({"code":-32601}));
}
#[test]
fn invalid_envelope() {
    corrupt(|r| r["jsonrpc"] = json!("1.0"));
    corrupt(|r| r["method"] = json!("profiles.create"));
}
#[test]
fn wrong_name() {
    corrupt(|r| r["result"]["name"] = json!("other"));
}
#[test]
fn wrong_paths() {
    corrupt(|r| r["result"]["path"] = json!("other"));
    corrupt(|r| r["result"]["receipt"]["path"] = json!("other"));
}
#[test]
fn wrong_labels() {
    corrupt(|r| r["result"]["receipt"]["launch_label"] = json!("other"));
    corrupt(|r| r["result"]["receipt"]["source_label"] = json!("other"));
}
#[test]
fn unexpected_alias() {
    corrupt(|r| r["result"]["receipt"]["alias_path"] = json!("other"));
    corrupt(|r| r["result"]["receipt"]["alias_collision"] = json!("other"));
}
#[test]
fn unexpected_mirroring() {
    corrupt(|r| {
        r["result"]["mirrored"]["auth"] = json!(true);
        r["result"]["receipt"]["mirrored"]["auth"] = json!(true);
    });
    corrupt(|r| r["result"]["mirrored"]["auth"] = json!(true));
}
#[test]
fn unexpected_flags() {
    corrupt(|r| r["result"]["ok"] = json!(false));
    corrupt(|r| r["result"]["soul_written"] = json!(true));
    corrupt(|r| r["result"]["receipt"]["skills_opted_out"] = json!(true));
}
#[test]
fn absent_receipt() {
    corrupt(|r| r["result"]["receipt"] = Value::Null);
}
