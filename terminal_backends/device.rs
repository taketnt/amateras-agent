//! Device operations are bound to a connected task. No device discovery,
//! stored grant, login credentials or transparent retries.
use super::{
    docker::{approved, TerminalHost},
    terminal_scope::TerminalScope,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const FETCH_CHUNK_BYTES: usize = 512 * 1024;
pub struct DeviceEnvironment {
    scope: TerminalScope,
    device: String,
    cwd: String,
    temp: String,
    windows: bool,
    timeout: u32,
}
pub fn build_device_environment(
    scope: &TerminalScope,
    descriptor: &Value,
    timeout: u32,
) -> Result<DeviceEnvironment, String> {
    let task = scope
        .bound_terminal_task()
        .filter(|s| !s.is_empty())
        .ok_or("No bound device task")?;
    if scope.owner().is_some() || descriptor["task_id"] != task || descriptor["connected"] != true {
        return Err("Device route unavailable".into());
    }
    let id = descriptor["device_id"]
        .as_str()
        .filter(|v| !v.trim().is_empty() && !v.chars().any(char::is_control))
        .ok_or("Device id required")?;
    Ok(DeviceEnvironment {
        scope: scope.clone(),
        device: id.into(),
        cwd: descriptor["cwd"].as_str().unwrap_or("~").into(),
        temp: descriptor["temp_dir"].as_str().unwrap_or("/tmp").into(),
        windows: descriptor["os"] == "windows",
        timeout: timeout.clamp(1, 86400),
    })
}
impl DeviceEnvironment {
    pub fn get_temp_dir(&self) -> &str {
        &self.temp
    }
    pub fn uses_windows_native_paths(&self) -> bool {
        self.windows
    }
    pub fn can_run_unasked(&self) -> bool {
        false
    }
    pub fn not_run(reply: &Value) -> bool {
        reply["returncode"] == 126 && (reply["not_run"] == true || reply["outcome_unknown"] == true)
    }
    pub fn execute(
        &self,
        host: &mut impl TerminalHost,
        exec_id: &str,
        command: &str,
        timeout: Option<u32>,
        cancelled: impl Fn() -> bool,
    ) -> Result<Value, String> {
        if exec_id.is_empty()
            || exec_id.len() > 128
            || !exec_id
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
            || command.trim().is_empty()
            || command.contains('\0')
        {
            return Err("Invalid device request".into());
        }
        let timeout = timeout.unwrap_or(self.timeout).clamp(1, 86400);
        let params = json!({"device_id":self.device,"exec_id":exec_id,"command":command,"cwd":self.cwd,"login":false,
            "timeout_s":timeout,"request_timeout_s":timeout+30});
        if cancelled() || !host.approve(&self.scope, "device.exec", &params) || cancelled() {
            return Ok(
                json!({"not_run":true,"returncode":126,"output":"Device operation cancelled or denied"}),
            );
        }
        let Ok(answer) = host.dispatch(&self.scope, "device.exec", &params) else {
            return Ok(
                json!({"outcome_unknown":true,"returncode":126,"output":"Device outcome unknown. Check before retrying."}),
            );
        };
        let mut output = answer["output"].as_str().unwrap_or("").to_owned();
        if answer["truncated"] == true {
            output.insert_str(0, "[earlier device output was cut]\n")
        }
        Ok(json!({"output":output,"returncode":answer["exit_code"].as_i64().unwrap_or(1)}))
    }
    pub fn cancel(&self, host: &mut impl TerminalHost, exec_id: &str) -> Result<Value, String> {
        approved(
            host,
            &self.scope,
            "device.cancel",
            &json!({"device_id":self.device,"exec_id":exec_id,"timeout_s":10}),
        )
    }
    /// A single explicit approval covers an immutable, bounded transfer.
    pub fn fetch_file_chunks(
        &self,
        host: &mut impl TerminalHost,
        path: &str,
        max_bytes: usize,
        prefix: &[u8],
        mut read: impl FnMut(&TerminalScope, &str, &str, usize, usize) -> Result<Vec<u8>, String>,
    ) -> Result<Vec<u8>, String> {
        if !super::file_sync::nonsecret_path(path) {
            return Err("Protected device file".into());
        }
        let stat = approved(
            host,
            &self.scope,
            "device.file_metadata",
            &json!({"device_id":self.device,"path":path}),
        )?;
        let size = stat["size"]
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .ok_or("Missing file size")?;
        let hash = stat["sha256"]
            .as_str()
            .filter(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
            .ok_or("Invalid file digest")?;
        if stat["regular"] != true
            || stat["public"] != true
            || size > max_bytes
            || prefix.len() > size
        {
            return Err("Device file refused".into());
        }
        let params = json!({"device_id":self.device,"path":path,"size":size,"sha256":hash});
        if !host.approve(&self.scope, "device.fetch", &params) {
            return Err("File transfer denied".into());
        }
        let mut data = prefix.to_vec();
        while data.len() < size {
            let count = (size - data.len()).min(FETCH_CHUNK_BYTES);
            let chunk = read(&self.scope, &self.device, path, data.len(), count)?;
            if chunk.len() != count {
                return Err("Incomplete device transfer".into());
            }
            data.extend(chunk);
        }
        if !format!("{:x}", Sha256::digest(&data)).eq_ignore_ascii_case(hash) {
            return Err("Device file changed".into());
        }
        Ok(data)
    }
}

crate::native::inputs::fields! {
    Chunk {
        output || "",
        returncode,
    }
}
