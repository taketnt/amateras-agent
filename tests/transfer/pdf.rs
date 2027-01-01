#[path = "temp.rs"]
mod temp;
use amateras_agent::{
    gateway::{
        runtime_bootstrap::Grant,
        session_controls::{AuthorityConnection, ControlResult},
    },
    tui_gateway::{contracts::base::PROTOCOL, method_ctx::Handler, session_transports::Transport},
};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use temp::Temp;

pub fn grant(scope: &str) -> Grant {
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
pub fn transport(scope: &str) -> Transport {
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
pub struct Owner {
    pub revoked: bool,
    pub reply: Option<Value>,
    pub calls: Vec<Value>,
    pub busy: bool,
}
fn receipt() -> Value {
    json!({"admission_id":"a","ref":{"profile_id":"work","session_id":"s"},"sequence":1,"status":"started","outcome":null,"authority_epoch":1,"execution_generation":1})
}
impl Handler for Owner {
    fn owns(&self, _: &AuthorityConnection, sid: &str) -> bool {
        !self.revoked && matches!(sid, "s" | "other")
    }
    fn call(&mut self, _: &AuthorityConnection, name: &str, p: &Value) -> ControlResult {
        if name == "session.resume" {
            return Ok(
                json!({"session_id":p["session_id"],"stored_session_id":p["session_id"],"messages":[],"message_count":0,"running":false,"authority_epoch":1,"replay_epoch":"epoch","last_sequence":0,"subscription_id":"sub","revision":1,"execution_generation":0,"pending":[],"prompts":[],"info":{"desktop_protocol":PROTOCOL}}),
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
pub fn rpc(t: &mut Transport, h: &mut Owner, method: &str, p: Value) -> Value {
    let q = json!({"jsonrpc":"2.0","id":7,"method":method,"params":p});
    let r = t.receive(h, &q.to_string(), 0).unwrap();
    assert_eq!(r["id"], 7);
    r
}
pub fn ok(t: &mut Transport, h: &mut Owner, method: &str, p: Value) -> Value {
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
pub fn probe(data: &[u8], _: &str) -> Option<&'static str> {
    match data.first()? {
        b'A' => Some("audio"),
        b'V' => Some("video"),
        b'X' => Some("image"),
        _ => None,
    }
}

use amateras_agent::tui_gateway::methods_prompt::*;
use std::{
    fs,
    sync::{Arc, Mutex},
};
pub fn page(index: u32) -> Vec<u8> {
    let mut bmp = vec![0u8; 58];
    bmp[..2].copy_from_slice(b"BM");
    bmp[10] = 54;
    bmp[14] = 40;
    bmp[18] = 1;
    bmp[22] = 1;
    bmp[26] = 1;
    bmp[28] = 24;
    bmp[54..58].copy_from_slice(&index.to_le_bytes());
    amateras_agent::hermes_cli::web_routers::chat_image_decode::bmp_to_png(&bmp).unwrap()
}
#[derive(Default)]
pub struct Options {
    pub count: Option<u32>,
    pub total: Option<u32>,
    pub error: Option<PdfError>,
    pub reverse: bool,
    pub same: bool,
    pub bad: Option<u32>,
    pub numbers: Vec<u32>,
    pub visible: Option<String>,
    pub calls: Vec<(Vec<u8>, PageRange)>,
    pub originals: Vec<PathBuf>,
}
#[derive(Clone, Default)]
pub struct Renderer(pub Arc<Mutex<Options>>);
impl PdfRenderer for Renderer {
    fn render(&self, data: &[u8], range: PageRange) -> Result<RenderedPdf, PdfError> {
        let mut o = self.0.lock().unwrap();
        o.calls.push((data.to_vec(), range));
        if let Some(e) = o.error {
            return Err(e);
        }
        let mut numbers = if o.numbers.is_empty() {
            (range.first()..)
                .take(o.count.unwrap_or(1) as usize)
                .collect::<Vec<_>>()
        } else {
            o.numbers.clone()
        };
        if o.reverse {
            numbers.reverse()
        }
        let pages = numbers
            .into_iter()
            .map(|n| {
                let bytes = if o.bad == Some(n) {
                    b"bad".to_vec()
                } else {
                    page(if o.same { 1 } else { n })
                };
                (n, bytes)
            })
            .collect();
        Ok(RenderedPdf {
            total: o.total,
            pages,
        })
    }
    fn visible_path(&self, p: &Path) -> Option<String> {
        let mut o = self.0.lock().unwrap();
        o.originals.push(p.into());
        o.visible.clone()
    }
}
pub struct Session {
    pub t: Transport,
    pub h: Owner,
    pub render: Renderer,
    temp: Temp,
}
pub fn input() -> Value {
    json!({"session_id":"s","content_base64":"JVBERi0xLjc="})
}
pub fn prompt() -> Value {
    json!({"session_id":"s","text":"send","submission_id":"id"})
}
impl Default for Session {
    fn default() -> Self {
        Self::new()
    }
}
impl Session {
    pub fn root(&self) -> &Path {
        &self.temp.0
    }
    pub fn new() -> Self {
        Self::open(true)
    }
    pub fn open(retain: bool) -> Self {
        let temp = Temp::new();
        let (mut t, h) = setup(&temp);
        let render = Renderer::default();
        let root = temp.0.join("originals");
        t.enable_pdf(
            "s",
            PdfAttachments::new(render.clone(), retain.then_some(root.as_path())).unwrap(),
        )
        .unwrap();
        Self { temp, t, h, render }
    }
    pub fn other(&mut self) {
        self.call("session.resume", json!({"session_id":"other"}));
        self.t
            .enable_media("other", &self.temp.0.join("cache"), probe)
            .unwrap();
        self.t
            .enable_pdf(
                "other",
                PdfAttachments::new(self.render.clone(), None).unwrap(),
            )
            .unwrap()
    }
    pub fn options(&self) -> std::sync::MutexGuard<'_, Options> {
        self.render.0.lock().unwrap()
    }
    pub fn call(&mut self, name: &str, p: Value) -> Value {
        ok(&mut self.t, &mut self.h, name, p)
    }
    pub fn rpc(&mut self, name: &str, p: Value) -> Value {
        rpc(&mut self.t, &mut self.h, name, p)
    }
    pub fn attach(&mut self, p: Value) -> Value {
        self.call("pdf.attach", p)
    }
    pub fn error(&mut self, p: Value, code: i32) {
        let r = self.rpc("pdf.attach", p);
        assert_eq!(r["error"]["code"], code, "{r}");
        assert!(r.get("result").is_none());
    }
    pub fn file(&self, name: &str) -> PathBuf {
        let path = self.temp.0.join(name);
        fs::write(&path, b"%PDF-1.6").unwrap();
        path
    }
    pub fn pick(&mut self, name: &str) -> Value {
        let p = self.file(name);
        self.t.select_pdf("s", &p).unwrap();
        json!({"session_id":"s","path":p})
    }
    pub fn send(&mut self) -> Value {
        self.call("prompt.submit", prompt());
        self.h.calls.last().unwrap().clone()
    }
    pub fn explicit(&mut self) {
        self.call("runtime.describe", json!({}));
    }
    pub fn image(&mut self) -> Value {
        self.call(
            "image.attach_bytes",
            json!({"session_id":"s","data":"R0lGODlh"}),
        )
    }
}
