use super::runtime_session_store::{LocalOwner, RuntimeSessionStore, WorkerResult};
use serde_json::{json, Value};
impl<H: LocalOwner> RuntimeSessionStore<H> {
    pub fn create_session(
        &mut self,
        sid: &str,
        source: &str,
        fields: &Value,
    ) -> WorkerResult<Value> {
        let mut payload = json!({"source":source});
        for key in [
            "model",
            "model_config",
            "system_prompt",
            "user_id",
            "session_key",
            "chat_id",
            "chat_type",
            "thread_id",
            "parent_session_id",
            "cwd",
            "profile_name",
            "git_repo_root",
            "origin_json",
            "display_name",
        ] {
            payload[key] = fields[key].clone()
        }
        self.value(sid, "session.create", payload)
    }
    pub fn set_session_title(&mut self, sid: &str, title: &str) -> WorkerResult<Value> {
        self.value(sid, "session.title", json!({"title":title,"source":"user"}))
    }
    pub fn set_auto_title(&mut self, sid: &str, title: &str, source: &str) -> WorkerResult<Value> {
        if !matches!(source, "derived" | "llm") {
            return Err("invalid_title_source");
        }
        self.value(sid, "session.title", json!({"title":title,"source":source}))
    }
    pub fn get_session_title_source(&mut self, sid: &str) -> WorkerResult<Value> {
        let row = self.get_session(sid)?;
        Ok(if row["title"].is_null() {
            Value::Null
        } else {
            row["title_source"].clone()
        })
    }
    pub fn set_session_title_source(&mut self, sid: &str, source: &str) -> WorkerResult<Value> {
        if !matches!(source, "derived" | "llm" | "user") {
            return Err("invalid_title_source");
        }
        self.value(sid, "session.title_source", json!({"source":source}))
    }
    pub fn get_next_title_in_lineage(&mut self, base: &str) -> WorkerResult<Value> {
        Ok(self.apply("session.next_title", json!({"base_title":base}))?["value"].clone())
    }
    pub fn touch_session_activity(&mut self, sid: &str, fields: &Value) -> WorkerResult<()> {
        self.check(sid)?;
        let mut payload = json!({"ts":fields["ts"],"description":fields["description"],"provenance":fields["provenance"]});
        if self.owner_takes_turn_clock() && !fields["turn_started_at"].is_null() {
            payload["turn_started_at"] = fields["turn_started_at"].clone()
        }
        self.apply("session.activity", payload)?;
        Ok(())
    }
    pub fn clear_session_activity_labels(&mut self, sid: &str) -> WorkerResult<()> {
        self.check(sid)?;
        self.apply("session.activity_clear", json!({}))?;
        Ok(())
    }
    pub fn set_latest_user_api_content(
        &mut self,
        sid: &str,
        content: &Value,
        api: &Value,
    ) -> WorkerResult<Value> {
        self.value(
            sid,
            "session.api_content",
            json!({"content":content,"api_content":api}),
        )
    }
    pub fn set_message_api_content(
        &mut self,
        sid: &str,
        row: u64,
        content: &Value,
        api: &Value,
    ) -> WorkerResult<Value> {
        self.value(
            sid,
            "session.message_api_content",
            json!({"row_id":row,"content":content,"api_content":api}),
        )
    }
    pub fn set_user_message_content(
        &mut self,
        sid: &str,
        row: u64,
        content: &Value,
        metadata: &Value,
    ) -> WorkerResult<Value> {
        let mut data = json!({"row_id":row,"content":content});
        if !metadata.is_null() {
            data["display_metadata"] = metadata.clone()
        }
        self.value(sid, "session.user_content", data)
    }
    pub fn end_session(&mut self, sid: &str, reason: &str) -> WorkerResult<()> {
        self.check(sid)?;
        self.apply("session.end", json!({"end_reason":reason}))?;
        Ok(())
    }
    pub fn session_lifecycle_statuses(&mut self, ids: &[&str]) -> WorkerResult<Value> {
        let mut result = json!({});
        for &id in ids {
            if !id.is_empty() {
                self.check(id)?
            }
        }
        if let Some(&id) = ids.iter().find(|id| !id.is_empty()) {
            result[id] = self.value(id, "session.lifecycle", json!({}))?
        }
        Ok(result)
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        error,
    }
    Row {
        title,
        title_source,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Scope {
        epoch,
    }
}

crate::native::inputs::required! {
    Result {
        error,
        value,
    }
    Scope {
        session_id,
    }
}

crate::native::inputs::assign! {
    Payload {
        set_display_metadata ["display_metadata"],
    }
}

crate::native::inputs::checks! {
    Result {
        has_error ["error"] truthy,
    }
}
