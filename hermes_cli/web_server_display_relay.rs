use serde_json::Value;
use std::collections::VecDeque;
#[derive(Default)]
pub struct ObserveWatch(VecDeque<Value>);
impl ObserveWatch {
    pub fn request(&mut self, frame: &Value) -> bool {
        let id = &frame["id"];
        if frame["method"] != "display.observe"
            || !(id.is_string() || id.is_i64() || id.is_u64())
            || self.0.contains(id)
        {
            return false;
        }
        if self.0.len() >= 32 {
            self.0.pop_front();
        }
        self.0.push_back(id.clone());
        true
    }
    pub fn response(&mut self, frame: &Value) -> bool {
        if frame.get("method").is_some() {
            return false;
        }
        let Some(pos) = self.0.iter().position(|id| id == &frame["id"]) else {
            return false;
        };
        self.0.remove(pos);
        frame.get("result").is_some_and(Value::is_object) && frame.get("error").is_none()
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct Admission {
        expires: f64,
        api_origin: String,
        admitted: Option<String>,
    }
}
