use serde_json::Value;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PromptSuggestionTrack {
    dismissed: bool,
    turn_id: Option<String>,
    turn_done: bool,
    text: Option<String>,
}

impl PromptSuggestionTrack {
    pub fn advance(&mut self, kind: &str, payload: &Value) -> bool {
        let id = payload["turn_id"].as_str().filter(|id| !id.is_empty());
        match kind {
            "message.start" => {
                let next = Self {
                    turn_id: id.map(str::to_owned),
                    ..Self::default()
                };
                let changed = *self != next;
                *self = next;
                changed
            }
            "message.complete" => !std::mem::replace(&mut self.turn_done, true),
            "prompt.suggestion"
                if self.turn_done && id.is_some() && id == self.turn_id.as_deref() =>
            {
                let Some(text) = payload["text"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return false;
                };
                let changed = self.dismissed || self.text.as_deref() != Some(text);
                self.text = Some(text.into());
                self.dismissed = false;
                changed
            }
            _ => false,
        }
    }

    pub fn offered(&self, draft: &str, busy: bool, blocked: bool) -> Option<&str> {
        if !draft.is_empty() || busy || blocked || self.dismissed || !self.turn_done {
            return None;
        }
        self.text.as_deref()
    }

    pub fn dismiss(&mut self, draft: &str, busy: bool, blocked: bool) -> bool {
        if self.offered(draft, busy, blocked).is_none() {
            return false;
        }
        self.dismissed = true;
        true
    }

    pub fn accept(&self, draft: &mut String, busy: bool, blocked: bool, completing: bool) -> bool {
        if completing {
            return false;
        }
        let Some(text) = self.offered(draft, busy, blocked) else {
            return false;
        };
        draft.push_str(text);
        true
    }
}

#[test]
fn only_completed_current_turn_can_offer_text() {
    use serde_json::json;
    let mut state = PromptSuggestionTrack::default();
    let event = json!({"turn_id":"a","text":" hello "});
    state.advance("message.start", &event);
    assert!(!state.advance("prompt.suggestion", &event));
    state.advance("message.complete", &event);
    assert!(state.advance("prompt.suggestion", &event));
    let mut draft = String::new();
    assert!(!state.accept(&mut draft, false, false, true));
    assert!(state.accept(&mut draft, false, false, false));
    assert_eq!(draft, "hello");
    assert!(state.dismiss("", false, false));
    assert!(state.offered("", false, false).is_none());
    state.advance("message.start", &json!({"turn_id":"b"}));
    state.advance("message.complete", &event);
    assert!(!state.advance("prompt.suggestion", &event));
}

crate::native::inputs::fields! {
    Payload {
        text,
        turn_id,
    }
}
