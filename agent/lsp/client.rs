use serde_json::{json, Value};
use std::{
    collections::{HashSet, VecDeque},
    io,
    path::Path,
};
pub fn file_uri(path: &Path) -> io::Result<String> {
    let mut uri = String::from("file://");
    for &b in std::path::absolute(path)?.as_os_str().as_encoded_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            uri.push(b as char)
        } else {
            uri.push_str(&format!("%{b:02X}"))
        }
    }
    Ok(uri)
}
pub fn as_disk_read(s: &str) -> String {
    s.strip_prefix('\u{feff}')
        .unwrap_or(s)
        .replace("\r\n", "\n")
        .replace('\r', "\n")
}
fn end_position(s: &str) -> Value {
    json!({"line":s.matches('\n').count(),"character":s.rsplit('\n').next().unwrap_or("").encode_utf16().count()})
}
struct Doc {
    uri: String,
    text: String,
    version: u64,
    push: Vec<Value>,
    pull: Vec<Value>,
}
#[derive(Default)]
pub struct Client {
    docs: VecDeque<Doc>,
    incremental: bool,
    running: bool,
    next_id: u64,
}
impl Client {
    pub fn initialize(&mut self, root: &Path) -> io::Result<Value> {
        let uri = file_uri(root)?;
        self.next_id += 1;
        Ok(
            json!({"jsonrpc":"2.0","id":self.next_id,"method":"initialize","params":{"processId":std::process::id(),"rootUri":uri,"workspaceFolders":[{"uri":uri,"name":root.file_name().unwrap_or_default().to_string_lossy()}],"capabilities":{"workspace":{"workspaceFolders":true},"textDocument":{"diagnostic":{},"publishDiagnostics":{"versionSupport":true},"synchronization":{"didSave":true}}}}}),
        )
    }
    pub fn initialized(&mut self, reply: &Value) -> io::Result<Value> {
        if reply["id"] != self.next_id || !reply["result"]["capabilities"].is_object() {
            return Err(io::Error::other("invalid initialize response"));
        }
        let kind = &reply["result"]["capabilities"]["textDocumentSync"];
        self.incremental = kind == 2 || kind["change"] == 2;
        self.running = true;
        Ok(notify("initialized", json!({})))
    }
    pub fn open_file(
        &mut self,
        path: &Path,
        language: &str,
        snapshot: Option<&str>,
    ) -> io::Result<(u64, Vec<Value>)> {
        if !self.running {
            return Err(io::Error::other("client not running"));
        }
        let text = match snapshot {
            Some(s) => as_disk_read(s),
            None => as_disk_read(&String::from_utf8_lossy(&std::fs::read(path)?)),
        };
        let uri = file_uri(path)?;
        let old = self
            .docs
            .iter()
            .position(|d| d.uri == uri)
            .and_then(|i| self.docs.remove(i));
        let mut messages = vec![notify(
            "workspace/didChangeWatchedFiles",
            json!({"changes":[{"uri":uri,"type":if old.is_some(){2}else{1}}]}),
        )];
        let version = if let Some(old) = old {
            let mut change = json!({"text":text});
            if self.incremental {
                change["range"] =
                    json!({"start":{"line":0,"character":0},"end":end_position(&old.text)})
            }
            let version = old.version + 1;
            messages.push(notify(
                "textDocument/didChange",
                json!({"textDocument":{"uri":uri,"version":version},"contentChanges":[change]}),
            ));
            version
        } else {
            messages.push(notify(
                "textDocument/didOpen",
                json!({"textDocument":{"uri":uri,"languageId":language,"version":0,"text":text}}),
            ));
            0
        };
        self.docs.push_back(Doc {
            uri,
            text,
            version,
            push: vec![],
            pull: vec![],
        });
        if self.docs.len() > 64 {
            let old = self.docs.pop_front().unwrap();
            messages.push(notify(
                "textDocument/didClose",
                json!({"textDocument":{"uri":old.uri}}),
            ))
        }
        Ok((version, messages))
    }
    pub fn save_file(&self, path: &Path) -> io::Result<Value> {
        if !self.running {
            return Err(io::Error::other("client not running"));
        }
        Ok(notify(
            "textDocument/didSave",
            json!({"textDocument":{"uri":file_uri(path)?}}),
        ))
    }
    pub fn diagnostics(
        &mut self,
        uri: &str,
        version: Option<u64>,
        pull: bool,
        items: Vec<Value>,
    ) -> bool {
        let Some(doc) = self.docs.iter_mut().find(|d| d.uri == uri) else {
            return false;
        };
        if version.is_some_and(|v| v != doc.version) || pull && version.is_none() {
            return false;
        }
        if pull {
            doc.pull = items
        } else {
            doc.push = items
        }
        true
    }
    pub fn diagnostics_for(&self, uri: &str) -> Vec<Value> {
        let mut seen = HashSet::new();
        self.docs
            .iter()
            .filter(|d| d.uri == uri)
            .flat_map(|d| d.push.iter().chain(&d.pull))
            .filter(|d| {
                seen.insert(
                    json!([
                        d["severity"].as_u64().unwrap_or(1),
                        d["code"],
                        d["source"],
                        d["message"],
                        d["range"]
                    ])
                    .to_string(),
                )
            })
            .cloned()
            .collect()
    }
    pub fn shutdown(&mut self) -> Value {
        self.running = false;
        self.docs.clear();
        self.next_id += 1;
        json!({"jsonrpc":"2.0","method":"shutdown","id":self.next_id,"params":null})
    }
}
fn notify(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","method":method,"params":params})
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct DocState {
        version: i64 => 0,
        text: String => "",
        push: Vec<std::collections::BTreeMap<String, serde_json::Value>> => [],
        pull: Vec<std::collections::BTreeMap<String, serde_json::Value>> => [],
        push_version: i64 => (-1),
        pull_version: i64 => (-1),
        seed_seen: bool => false,
    }
}

pub fn matches_live_states(value: &str) -> bool {
    matches!(value, "starting" | "running")
}

crate::native::inputs::fields! {
    Msg {
        method => "",
        params,
        result,
    }
    Params {
        diagnostics || [],
        items || [],
        uri,
        version,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        section,
    }
    Result {
        capabilities || {},
        related_documents ["relatedDocuments"],
    }
}

pub const STREAM_LIMIT: usize = 16 * 1024 * 1024;
pub const INITIALIZE_TIMEOUT: f64 = 45.0;
pub const DIAGNOSTICS_REQUEST_TIMEOUT: f64 = 3.0;
pub const SHUTDOWN_GRACE: f64 = 1.0;
pub const MAX_CONTENT_MODIFIED_RETRIES: usize = 3;
pub const RETRY_BASE_DELAY: f64 = 0.5;
pub const STDERR_TAIL_LINES: usize = 30;
pub const MAX_TRACKED_FILES: usize = 64;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Report {
        items,
    }
}

crate::native::inputs::required! {
    Msg {
        error,
    }
    Params {
        uri,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Msg {
        error ["error"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    End {
        character => 0,
        line => 0,
    }
    Err {
        data,
        message => "unknown",
    }
    Rng {
        end || {},
        start || {},
    }
    Start {
        character => 0,
        line => 0,
    }
    Sync {
        change,
    }
}

crate::native::inputs::assign! {
    Change {
        set_range ["range"],
    }
}
