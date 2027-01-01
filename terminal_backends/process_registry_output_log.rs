//! Log paths are relative to the trusted profile. The host owns private, no-follow file access.
use super::process_registry::{Exit, ProcessKey, RegistryResult, Update};
use std::path::{Path, PathBuf};
pub const FINAL_DRAIN_MAX_BYTES: usize = 1 << 20;
pub const CHUNK_BYTES: usize = 65536;
pub fn output_dir(home: &Path) -> PathBuf {
    home.join("logs").join("process-output")
}
pub fn worker_output_log(home: &Path, id: &str, worker: bool) -> Option<PathBuf> {
    (worker && super::process_registry_checkpoint::valid_id(id))
        .then(|| output_dir(home).join(format!("{id}.log")))
}
pub fn adoptable_log(home: &Path, path: &Path, key: &ProcessKey) -> bool {
    worker_output_log(home, &key.id, true).as_deref() == Some(path) && key.generation != 0
}
pub fn exit_path(log: &Path) -> PathBuf {
    log.with_extension("exit")
}
pub fn recorded_exit_code(bytes: &[u8]) -> Option<i32> {
    std::str::from_utf8(bytes)
        .ok()?
        .trim_start_matches('\u{feff}')
        .trim()
        .parse()
        .ok()
}
/// Implementations verify ownership, the log's pinned file identity and its process generation
/// before reading. Return at most the requested number of bytes.
pub trait OutputHost {
    fn read_at(
        &mut self,
        key: &ProcessKey,
        log: &Path,
        offset: u64,
        limit: usize,
    ) -> RegistryResult<Vec<u8>>;
    fn read_exit(&mut self, key: &ProcessKey, path: &Path) -> RegistryResult<Option<Vec<u8>>>;
    fn sanitize(&self, key: &ProcessKey, text: &str, final_chunk: bool) -> String;
}
pub struct LogReader {
    key: ProcessKey,
    path: PathBuf,
    offset: u64,
    finished: bool,
}
impl LogReader {
    pub fn new(home: &Path, key: &ProcessKey, path: &Path) -> RegistryResult<Self> {
        if !adoptable_log(home, path, key) {
            return Err("invalid process log");
        }
        Ok(Self {
            key: key.clone(),
            path: path.to_owned(),
            offset: 0,
            finished: false,
        })
    }
    pub fn read(&mut self, host: &mut impl OutputHost, running: bool) -> RegistryResult<Update> {
        if self.finished {
            return Err("log already drained");
        }
        let mut bytes = Vec::new();
        let cap = if running {
            CHUNK_BYTES
        } else {
            FINAL_DRAIN_MAX_BYTES
        };
        while bytes.len() < cap {
            let limit = CHUNK_BYTES.min(cap - bytes.len());
            let offset = self
                .offset
                .checked_add(bytes.len() as u64)
                .ok_or("log offset overflow")?;
            let chunk = host.read_at(&self.key, &self.path, offset, limit)?;
            if chunk.len() > limit {
                return Err("oversized log read");
            }
            if chunk.is_empty() {
                break;
            }
            bytes.extend(chunk);
        }
        let exit = if running {
            None
        } else {
            let code = host
                .read_exit(&self.key, &exit_path(&self.path))?
                .as_deref()
                .and_then(recorded_exit_code);
            Some(Exit {
                code: Some(code.unwrap_or(-1)),
                reason: if code.is_some() { "exited" } else { "lost" }.into(),
                source: code.is_none().then(|| "backend_lost".into()),
            })
        };
        let delta = super::process_registry_env_log::log_delta(
            &bytes,
            0,
            exit.as_ref().and_then(|e| e.code),
        );
        self.offset = self
            .offset
            .checked_add(delta.size)
            .ok_or("log offset overflow")?;
        self.finished = !running;
        Ok(Update {
            key: self.key.clone(),
            output: host.sanitize(&self.key, &delta.delta, !running),
            exit,
            interrupted: false,
        })
    }
}

pub const TAIL_SECONDS: f64 = 0.2;
