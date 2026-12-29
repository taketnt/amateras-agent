use super::local::{idle_unload_seconds, normalize_local_model};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

pub struct ModelLease<T> {
    model: Option<(String, T)>,
    touched: Instant,
    timeout: Duration,
}
impl<T> Default for ModelLease<T> {
    fn default() -> Self {
        Self {
            model: None,
            touched: Instant::now(),
            timeout: Duration::ZERO,
        }
    }
}
impl<T> ModelLease<T> {
    pub fn unload_idle(&mut self, now: Instant) -> bool {
        if !self.timeout.is_zero() && now.saturating_duration_since(self.touched) >= self.timeout {
            return self.model.take().is_some();
        }
        false
    }
    pub fn get(&mut self, name: &str) -> Option<&mut T> {
        self.unload_idle(Instant::now());
        let (key, model) = self.model.as_mut()?;
        if key != name {
            return None;
        }
        self.touched = Instant::now();
        Some(model)
    }
    pub fn warm_stt_provider(
        &mut self,
        provider: &str,
        cfg: &Value,
        approved: bool,
        load_installed: impl FnOnce(&str) -> Result<T, String>,
    ) -> Value {
        let mut result = json!({"provider":provider,"warmed":false,"action":"noop"});
        if !approved || !matches!(provider, "local" | "local_command") {
            return result;
        }
        if provider == "local_command" {
            result["warmed"] = json!(true);
            return result;
        }
        let local = &cfg["local"];
        let name = normalize_local_model(local["model"].as_str().unwrap_or_default());
        let start = Instant::now();
        let cached = self.get(name).is_some();
        if !cached {
            match load_installed(name) {
                Ok(model) => self.model = Some((name.into(), model)),
                Err(error) => {
                    return json!({"provider":provider,"warmed":false,"action":"error","error":error})
                }
            }
        }
        self.touched = Instant::now();
        self.timeout = Duration::from_secs(idle_unload_seconds(local));
        json!({"provider":provider,"warmed":true,"action":if cached{"cached"}else{"loaded"},"elapsed_ms":start.elapsed().as_millis()})
    }
}
