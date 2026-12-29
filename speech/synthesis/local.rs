use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
};
pub const DEFAULT_KITTENTTS_MODEL: &str = "KittenML/kitten-tts-nano-0.8-int8";
pub const DEFAULT_KITTENTTS_VOICE: &str = "Jasper";
pub const DEFAULT_PIPER_VOICE: &str = "en_US-lessac-medium";
pub struct ModelCache<T>(VecDeque<(String, T)>);
impl<T> Default for ModelCache<T> {
    fn default() -> Self {
        Self(VecDeque::new())
    }
}
impl<T> ModelCache<T> {
    pub fn get_or_load<E>(
        &mut self,
        key: &str,
        load: impl FnOnce() -> Result<T, E>,
    ) -> Result<&T, E> {
        let item = if let Some(i) = self.0.iter().position(|v| v.0 == key) {
            self.0.remove(i).unwrap()
        } else {
            (key.into(), load()?)
        };
        self.0.push_back(item);
        if self.0.len() > 3 {
            self.0.pop_front();
        }
        Ok(&self.0.back().unwrap().1)
    }
    pub fn clear(&mut self) -> usize {
        let n = self.0.len();
        self.0.clear();
        n
    }
}
pub fn resolve_piper_voice_path(voice: &str, dir: &Path) -> Option<PathBuf> {
    let voice = if voice.is_empty() {
        DEFAULT_PIPER_VOICE
    } else {
        voice
    };
    let path = Path::new(voice);
    if voice.to_ascii_lowercase().ends_with(".onnx") && path.is_file() {
        return Some(path.into());
    }
    if voice.contains(['/', '\\', ':']) || voice == ".." {
        return None;
    }
    let file = dir.join(format!("{voice}.onnx"));
    (file.is_file() && dir.join(format!("{voice}.onnx.json")).is_file()).then_some(file)
}
pub fn piper_config(cfg: &Value, home: &Path) -> Result<(PathBuf, String, Value), &'static str> {
    let c = &cfg["piper"];
    let dir = c["voices_dir"]
        .as_str()
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home.join("cache/piper-voices"));
    let path = resolve_piper_voice_path(c["voice"].as_str().unwrap_or(DEFAULT_PIPER_VOICE), &dir)
        .ok_or("Piper voice unavailable locally")?;
    let cuda = c["use_cuda"].as_bool().unwrap_or(false);
    let key = format!("{}::cuda={cuda}", path.display());
    let advanced = [
        "speaker_id",
        "length_scale",
        "noise_scale",
        "noise_w_scale",
        "volume",
        "normalize_audio",
    ]
    .iter()
    .any(|k| c.get(*k).is_some());
    let knobs = if advanced {
        json!({"speaker_id":c["speaker_id"].as_i64().unwrap_or(0),
        "length_scale":c["length_scale"].as_f64().unwrap_or(1.0),"noise_scale":c["noise_scale"].as_f64().unwrap_or(0.667),
        "noise_w_scale":c["noise_w_scale"].as_f64().unwrap_or(0.8),"volume":c["volume"].as_f64().unwrap_or(1.0),
        "normalize_audio":c["normalize_audio"].as_bool().unwrap_or(true)})
    } else {
        Value::Null
    };
    Ok((path, key, knobs))
}
pub fn kittentts_config(cfg: &Value) -> Value {
    let c = &cfg["kittentts"];
    json!({"model":c["model"].as_str().unwrap_or(DEFAULT_KITTENTTS_MODEL),"voice":c["voice"].as_str().unwrap_or(DEFAULT_KITTENTTS_VOICE),
        "speed":c["speed"].as_f64().unwrap_or(1.0),"clean_text":c["clean_text"].as_bool().unwrap_or(true)})
}
