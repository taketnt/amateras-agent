//! Teams meeting summaries. The host owns the Graph session and outbound URL policy.
use super::adapter::{https_host, text};
use serde_json::{json, Value};
use std::fmt::Write;

pub trait SummaryTransport {
    /// Check the destination against the configured webhook allowlist. Never follow redirects.
    fn post_webhook(&mut self, url: &str, body: &Value, timeout_secs: u64) -> Result<u16, String>;
    /// Use the configured Microsoft Graph origin only. Without a token require an authenticated client.
    fn post_graph(
        &mut self,
        path: &str,
        token: Option<&str>,
        body: &Value,
    ) -> Result<Value, String>;
}

fn segment(id: &str) -> Result<String, String> {
    if matches!(id, "" | "." | "..") {
        return Err("Missing or invalid Teams destination".into());
    }
    let mut encoded = String::new();
    for b in id.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            encoded.push(b as char);
        } else {
            let _ = write!(encoded, "%{b:02X}");
        }
    }
    Ok(encoded)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn render(payload: &Value, html: bool) -> String {
    let title = text(&payload["title"])
        .map(str::to_owned)
        .unwrap_or_else(|| {
            format!(
                "Meeting summary: {}",
                text(&payload["meeting_ref"]["meeting_id"]).unwrap_or("Meeting")
            )
        });
    let summary = text(&payload["summary"]).unwrap_or("No summary available.");
    let mut body = if html {
        format!(
            "<h2>{}</h2><h3>Summary</h3><p>{}</p>",
            escape(&title),
            escape(summary)
        )
    } else {
        format!("**{title}**\n\nSummary: {summary}")
    };
    for (key, heading) in [
        ("key_decisions", "Key decisions"),
        ("action_items", "Action items"),
        ("risks", "Risks"),
    ] {
        let items = payload[key]
            .as_array()
            .into_iter()
            .flatten()
            .map(|value| {
                value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string())
            })
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>();
        if html {
            let _ = write!(body, "<h3>{heading}</h3>");
            if items.is_empty() {
                body.push_str("<p>None</p>");
            } else {
                body.push_str("<ul>");
                for item in items {
                    let _ = write!(body, "<li>{}</li>", escape(&item));
                }
                body.push_str("</ul>");
            }
        } else {
            let _ = write!(body, "\n\n{heading}:");
            if items.is_empty() {
                body.push_str("\n- None");
            }
            for item in items {
                let _ = write!(body, "\n- {}", item.trim());
            }
        }
    }
    body
}

pub fn render_summary_markdown(payload: &Value) -> String {
    render(payload, false)
}

pub fn render_summary_html(payload: &Value) -> String {
    render(payload, true)
}

pub struct TeamsSummaryWriter<'a> {
    pub platform: &'a Value,
    pub env: &'a Value,
    pub transport: &'a mut dyn SummaryTransport,
}

impl TeamsSummaryWriter<'_> {
    fn resolve(&self, config: &Value) -> Value {
        let mut map = self.platform["extra"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        map.entry("access_token")
            .or_insert_with(|| self.platform["token"].clone());
        map.entry("channel_id")
            .or_insert_with(|| self.platform["home_channel"]["chat_id"].clone());
        if let Some(fields) = config.as_object() {
            map.extend(fields.clone());
        }
        for (key, var) in [
            ("delivery_mode", "TEAMS_DELIVERY_MODE"),
            ("incoming_webhook_url", "TEAMS_INCOMING_WEBHOOK_URL"),
            ("access_token", "TEAMS_GRAPH_ACCESS_TOKEN"),
            ("team_id", "TEAMS_TEAM_ID"),
            ("channel_id", "TEAMS_CHANNEL_ID"),
            ("chat_id", "TEAMS_CHAT_ID"),
        ] {
            if map.get(key).and_then(text).is_none() && text(&self.env[var]).is_some() {
                map.insert(key.into(), self.env[var].clone());
            }
        }
        Value::Object(map)
    }

    pub fn write_summary(
        &mut self,
        payload: &Value,
        config: &Value,
        existing: Option<&Value>,
    ) -> Result<Value, String> {
        let c = self.resolve(config);
        let resend = &c["force_resend"];
        if let Some(old) = existing.filter(|v| v.as_object().is_some_and(|m| !m.is_empty())) {
            if !(resend.as_bool() == Some(true)
                || resend.as_i64() == Some(1)
                || matches!(
                    text(resend).unwrap_or("").to_ascii_lowercase().as_str(),
                    "1" | "true" | "yes" | "on"
                ))
            {
                return Ok(old.clone());
            }
        }
        let hook = text(&c["incoming_webhook_url"]);
        let mode = text(&c["delivery_mode"])
            .or_else(|| text(&c["mode"]))
            .unwrap_or(if hook.is_some() {
                "incoming_webhook"
            } else {
                "graph"
            })
            .to_ascii_lowercase();
        match mode.as_str() {
            "incoming_webhook" => {
                let url = hook
                    .filter(|url| https_host(url).is_some())
                    .ok_or("Teams requires an HTTPS webhook")?;
                let status = self
                    .transport
                    .post_webhook(url, &json!({"text":render_summary_markdown(payload)}), 20)
                    .map_err(|_| "Teams webhook delivery failed")?;
                if !(200..300).contains(&status) {
                    return Err(format!("Teams webhook failed ({status})"));
                }
                // Webhook URLs contain credentials. Do not put them in the delivery log.
                Ok(
                    json!({"delivery_mode":"incoming_webhook","status_code":status,"delivered":true}),
                )
            }
            "graph" => {
                let (path, mut target) = if let Some(id) = text(&c["chat_id"]) {
                    (
                        format!("/chats/{}/messages", segment(id)?),
                        json!({"target_type":"chat","chat_id":id}),
                    )
                } else {
                    let team = text(&c["team_id"]).ok_or("Missing Teams team_id")?;
                    let channel = text(&c["channel_id"]).ok_or("Missing Teams channel_id")?;
                    (
                        format!(
                            "/teams/{}/channels/{}/messages",
                            segment(team)?,
                            segment(channel)?
                        ),
                        json!({"target_type":"channel","team_id":team,"channel_id":channel}),
                    )
                };
                let body =
                    json!({"body":{"contentType":"html","content":render_summary_html(payload)}});
                let result = self
                    .transport
                    .post_graph(&path, text(&c["access_token"]), &body)
                    .map_err(|_| "Teams Graph delivery failed")?;
                target["delivery_mode"] = json!("graph");
                target["message_id"] = result["id"].clone();
                target["web_url"] = result["webUrl"].clone();
                Ok(target)
            }
            _ => Err("Unknown Teams delivery mode".into()),
        }
    }
}

crate::hermes_cli::config::readers! {
    Config {
        incoming_webhook_url,
        chat_id,
        team_id,
        channel_id,
        access_token,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Config {
        channel_id || "",
        chat_id || "",
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Merged {
        delivery_mode_or_mode ["delivery_mode", "mode"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        incoming_webhook_url || "",
        team_id || "",
    }
    Merged {
        channel_id,
        chat_id,
        delivery_mode,
        force_resend,
        incoming_webhook_url,
        mode || "",
        team_id,
    }
}

crate::native::inputs::normalized! {
    Config {
        channel_id_strip ["channel_id"] trim true true => "",
        chat_id_strip ["chat_id"] trim true true => "",
        incoming_webhook_url_strip ["incoming_webhook_url"] trim true true => "",
        team_id_strip ["team_id"] trim true true => "",
    }
    Merged {
        mode_strip_lower ["mode"] trim_lower false true => "",
    }
}
