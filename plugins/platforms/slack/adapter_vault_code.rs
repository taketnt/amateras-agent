//! Private verification-code dialogs. This module accepts authenticated Slack
//! interactions only. Disable raw frame logging in the transport before dispatch.
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

pub const OPEN_ACTION: &str = "amateras_vault_code_open";
pub const VIEW_CALLBACK: &str = "amateras_vault_code_submit";
pub const BLOCK_ID: &str = "amateras_vault_code_block";
pub const INPUT_ACTION: &str = "amateras_vault_code_value";
pub const REQUESTS_MAX: usize = 200;
const ENDED: &str = "This verification code request has ended.";
const NOT_AUTHOR: &str = "Only the requester can enter the verification code.";

pub fn drop_vault_code_frame(frame: &str) -> bool {
    [
        VIEW_CALLBACK,
        INPUT_ACTION,
        "view_submission",
        "hermes_vault_code_submit",
    ]
    .iter()
    .any(|marker| frame.contains(*marker))
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
fn limit(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

pub struct Prompt<'a> {
    pub team: &'a str,
    pub channel: &'a str,
    pub user: &'a str,
    pub site: &'a str,
    pub hint: &'a str,
    pub timeout: Duration,
    pub metadata: &'a Value,
}
pub struct Posted {
    pub channel: String,
    pub message_ts: String,
}

pub trait VaultHost {
    /// Use a fresh 18-byte or longer system CSPRNG token, encoded as unpadded base64url.
    fn random_token(&mut self) -> Option<String>;
    fn post(
        &mut self,
        team: &str,
        channel: &str,
        metadata: &Value,
        payload: Value,
    ) -> Option<Posted>;
    fn schedule_expiry(&mut self, deadline: Instant);
    fn finalize(&mut self, team: &str, posted: &Posted, text: &str, notice: &'static str);
    fn acknowledge(&mut self, response: Value);
    fn ephemeral(
        &mut self,
        team: &str,
        channel: &str,
        user: &str,
        thread: Option<&str>,
        text: &'static str,
    );
    fn open_modal(&mut self, team: &str, trigger: &str, view: Value) -> bool;
}

struct Card {
    token: String,
    user: String,
    team: String,
    site: String,
    text: String,
    posted: Posted,
    deadline: Instant,
    submit: Box<dyn FnOnce(&str) -> bool + Send>,
}

impl Card {
    fn matches(&self, user: &str, team: &str) -> bool {
        self.user == user && self.team == team
    }
    fn retire(self, host: &mut dyn VaultHost, notice: &'static str) {
        host.finalize(&self.team, &self.posted, &self.text, notice);
    }
}

#[derive(Default)]
pub struct SlackVaultCode {
    cards: VecDeque<Card>,
}

impl SlackVaultCode {
    pub fn send_vault_code_prompt(
        &mut self,
        host: &mut dyn VaultHost,
        prompt: Prompt<'_>,
        submit: impl FnOnce(&str) -> bool + Send + 'static,
    ) -> Result<String, &'static str> {
        if prompt.team.is_empty()
            || prompt.channel.is_empty()
            || prompt.user.is_empty()
            || prompt.timeout.is_zero()
        {
            return Err("Missing Slack verification context");
        }
        let deadline = Instant::now()
            .checked_add(prompt.timeout)
            .ok_or("Invalid timeout")?;
        let token = host
            .random_token()
            .filter(|s| {
                s.len() >= 24
                    && s.len() <= 2000
                    && s.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                    && !self.cards.iter().any(|c| c.token == *s)
            })
            .ok_or("Invalid request token")?;
        let title = format!("Verification code for {}", escape(prompt.site));
        let mut text = format!(
            "*{title}*\nEnter the code for {} in the private dialog.",
            escape(prompt.site)
        );
        if !prompt.hint.is_empty() {
            text.push('\n');
            text.push_str(&escape(&limit(prompt.hint, 300)));
        }
        let text = limit(&text, 3000);
        let payload = json!({"text":title,"blocks":[
            {"type":"section","text":{"type":"mrkdwn","text":text}},
            {"type":"actions","elements":[{"type":"button","style":"primary","value":token,
                "action_id":OPEN_ACTION,"text":{"type":"plain_text","text":"Enter code"}}]}
        ]});
        let mut posted = host
            .post(prompt.team, prompt.channel, prompt.metadata, payload)
            .filter(|p| !p.message_ts.is_empty())
            .ok_or("Could not post verification prompt")?;
        if posted.channel.is_empty() {
            posted.channel = prompt.channel.into();
        }
        let ts = posted.message_ts.clone();
        if self.cards.len() >= REQUESTS_MAX {
            if let Some(old) = self.cards.pop_front() {
                old.retire(host, ENDED);
            }
        }
        self.cards.push_back(Card {
            token,
            user: prompt.user.into(),
            team: prompt.team.into(),
            site: prompt.site.into(),
            text,
            posted,
            deadline,
            submit: Box::new(submit),
        });
        host.schedule_expiry(deadline);
        Ok(ts)
    }

    /// Invoke from the host timer. Late callbacks cannot revive an expired request.
    pub fn expire(&mut self, host: &mut dyn VaultHost) {
        let now = Instant::now();
        while let Some(i) = self.cards.iter().position(|c| c.deadline <= now) {
            if let Some(card) = self.cards.remove(i) {
                card.retire(host, ENDED);
            }
        }
    }

    fn lookup(&self, token: &str, user: &str, team: &str) -> Result<usize, &'static str> {
        let i = self
            .cards
            .iter()
            .position(|c| c.token == token && Instant::now() < c.deadline)
            .ok_or(ENDED)?;
        if !self.cards[i].matches(user, team) {
            return Err(NOT_AUTHOR);
        }
        Ok(i)
    }

    /// team must be the installation authenticated by the transport.
    pub fn handle_vault_code_open(
        &self,
        host: &mut dyn VaultHost,
        team: &str,
        body: &Value,
        action: &Value,
    ) -> bool {
        if action["action_id"] != OPEN_ACTION {
            return false;
        }
        host.acknowledge(json!({}));
        let user = body["user"]["id"].as_str().unwrap_or_default();
        let channel = body["channel"]["id"].as_str().unwrap_or_default();
        let token = action["value"].as_str().unwrap_or_default();
        let index = match self.lookup(token, user, team) {
            Ok(i) => i,
            Err(notice) => {
                host.ephemeral(
                    team,
                    channel,
                    user,
                    body["message"]["thread_ts"].as_str(),
                    notice,
                );
                return false;
            }
        };
        let card = &self.cards[index];
        let Some(trigger) = body["trigger_id"].as_str().filter(|s| !s.is_empty()) else {
            return false;
        };
        let view = json!({
            "type":"modal","callback_id":VIEW_CALLBACK,"private_metadata":token,
            "title":{"type":"plain_text","text":"Verification code"},
            "submit":{"type":"plain_text","text":"Enter code"},
            "blocks":[{"type":"input","block_id":BLOCK_ID,
                "label":{"type":"plain_text","text":limit(&format!("Enter code for {}",card.site),2000)},
                "element":{"type":"plain_text_input","action_id":INPUT_ACTION,"max_length":32}}]
        });
        host.open_modal(team, trigger, view)
    }

    pub fn handle_vault_code_submit(
        &mut self,
        host: &mut dyn VaultHost,
        team: &str,
        body: &Value,
    ) -> bool {
        let view = &body["view"];
        if view["callback_id"] != VIEW_CALLBACK {
            return false;
        }
        let token = view["private_metadata"].as_str().unwrap_or_default();
        let user = body["user"]["id"].as_str().unwrap_or_default();
        let error =
            |message: &str| json!({"response_action":"errors","errors":{(BLOCK_ID):message}});
        let index = match self.lookup(token, user, team) {
            Ok(i) => i,
            Err(notice) => {
                host.acknowledge(error(notice));
                return false;
            }
        };
        let Some(card) = self.cards.remove(index) else {
            return false;
        };
        let value = view["state"]["values"][BLOCK_ID][INPUT_ACTION]["value"]
            .as_str()
            .unwrap_or_default()
            .trim();
        let accepted = !value.is_empty() && value.chars().count() <= 32 && (card.submit)(value);
        host.acknowledge(if accepted { json!({}) } else { error(ENDED) });
        host.finalize(
            &card.team,
            &card.posted,
            &card.text,
            if accepted {
                "Verification code submitted."
            } else {
                ENDED
            },
        );
        accepted
    }
}

pub const HINT_LIMIT: usize = 300;
pub const MODAL_TITLE_LIMIT: usize = 24;
