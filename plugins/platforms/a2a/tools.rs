use super::{
    card_signature::{verify_card_signatures, SignatureVerifier, TrustedSigners},
    protocol::{extract_text, text, text_message},
};
use serde_json::{json, Value};
use std::collections::BTreeMap;
#[derive(Debug, PartialEq)]
struct Origin(String, String, u16);
fn origin(url: &str) -> Result<(Origin, &str, &str), String> {
    if url
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return Err("invalid peer URL".into());
    }
    let (scheme, rest) = url.split_once("://").ok_or("invalid scheme")?;
    let scheme = scheme.to_ascii_lowercase();
    let default = match scheme.as_str() {
        "https" => 443,
        "http" => 80,
        _ => return Err("HTTP(S) peer required".into()),
    };
    let split = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, suffix) = rest.split_at(split);
    if !authority.is_ascii() || authority.contains(['@', '%']) {
        return Err("invalid peer authority".into());
    }
    let (host, port) = if authority.starts_with('[') {
        let (h, r) = authority.split_once(']').ok_or("invalid IPv6 host")?;
        let ip = h[1..]
            .parse::<std::net::Ipv6Addr>()
            .map_err(|_| "invalid IPv6 host")?;
        (
            ip.to_string(),
            if r.is_empty() {
                None
            } else {
                Some(r.strip_prefix(':').ok_or("invalid port")?)
            },
        )
    } else {
        let (h, p) = authority
            .split_once(':')
            .map_or((authority, None), |(h, p)| (h, Some(p)));
        if !h
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
        {
            return Err("invalid peer host".into());
        }
        (h.trim_end_matches('.').to_ascii_lowercase(), p)
    };
    if host.is_empty() {
        return Err("missing host".into());
    }
    let port = port
        .map(|p| p.parse::<u16>())
        .transpose()
        .map_err(|_| "invalid port")?
        .unwrap_or(default);
    Ok((
        Origin(scheme, host, port),
        authority,
        suffix.split('#').next().unwrap_or(""),
    ))
}
pub fn rpc_endpoint(base: &str, card: &Value) -> Result<(String, String), String> {
    let (configured, authority, _) = origin(base)?;
    let iface = card["supportedInterfaces"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|v| v["protocolBinding"] == "JSONRPC" && !text(&v["url"]).is_empty());
    let candidate = text(&iface.unwrap_or(card)["url"]);
    if let Ok((target, _, suffix)) = origin(candidate) {
        if configured == target {
            return Ok((
                format!("{}://{}{}", configured.0, authority, suffix),
                iface
                    .map(|v| text(&v["tenant"]))
                    .unwrap_or_default()
                    .to_owned(),
            ));
        }
    }
    Ok((base.trim_end_matches('/').into(), String::new()))
}
pub fn reply_text(result: &Value) -> String {
    let payload = result
        .get("task")
        .or_else(|| result.get("message"))
        .unwrap_or(result);
    for a in payload["artifacts"].as_array().into_iter().flatten() {
        let reply = extract_text(a);
        if !reply.is_empty() {
            return reply;
        }
    }
    extract_text(payload["status"].get("message").unwrap_or(payload))
}

pub struct Peer {
    pub url: String,
    pub tenant: String,
    pub capabilities: Vec<String>,
    pub require_signature: bool,
}
pub trait Transport: SignatureVerifier {
    /// The host selects the configured peer credential. Never follow redirects.
    fn card(&self, name: &str, base: &str) -> Result<Value, String>;
    fn send(&self, name: &str, url: &str, request: &Value) -> Result<Value, String>;
    fn redact(&self, message: &str) -> String;
    fn new_id(&self) -> String;
}
pub struct Client<T> {
    pub peers: BTreeMap<String, Peer>,
    pub trusted: TrustedSigners,
    pub transport: T,
}
impl<T: Transport> Client<T> {
    pub fn discover(&self, name: &str) -> Result<Value, String> {
        let peer = self.peers.get(name).ok_or("unknown peer")?;
        origin(&peer.url)?;
        let card = self.transport.card(name, &peer.url)?;
        if !card.is_object() {
            return Err("invalid agent card".into());
        }
        verify_card_signatures(
            &card,
            &self.trusted,
            peer.require_signature,
            &self.transport,
        )?;
        Ok(card)
    }
    pub fn call(&self, name: &str, message: &str, context: &str) -> Result<Value, String> {
        let peer = self.peers.get(name).ok_or("unknown peer")?;
        let card = self.discover(name)?;
        let (url, mut tenant) = rpc_endpoint(&peer.url, &card)?;
        if tenant.is_empty() {
            tenant = peer.tenant.clone();
        }
        let ctx = if context.is_empty() {
            format!("ctx-{}", self.transport.new_id())
        } else {
            context.into()
        };
        let mut params = json!({"message":text_message("ROLE_USER",&self.transport.redact(message),&ctx,&self.transport.new_id())});
        if !tenant.is_empty() {
            params["tenant"] = tenant.into();
        }
        let id = self.transport.new_id();
        let response = self.transport.send(
            name,
            &url,
            &json!({"jsonrpc":"2.0","id":id,"method":"SendMessage","params":params}),
        )?;
        if response["id"] != id
            || response["jsonrpc"] != "2.0"
            || response.get("error").is_some()
            || !response["result"].is_object()
        {
            return Err("invalid or failed peer response".into());
        }
        let result = &response["result"];
        let task = result
            .get("task")
            .or_else(|| result.get("message"))
            .unwrap_or(result);
        Ok(
            json!({"agent":name,"reply":reply_text(result),"context_id":task["contextId"].as_str().unwrap_or(&ctx),"state":task["status"]["state"]}),
        )
    }
    pub fn matching_peers(&self, capability: &str) -> Vec<&str> {
        self.peers
            .iter()
            .filter(|(_, p)| capability == "*" || p.capabilities.iter().any(|c| c == capability))
            .map(|(name, _)| name.as_str())
            .collect()
    }
}

impl<T: Transport + Sync> Client<T> {
    pub fn orchestrate(
        &self,
        capability: &str,
        message: &str,
        context: &str,
        mode: &str,
    ) -> Result<String, String> {
        if capability.trim().is_empty() || message.trim().is_empty() {
            return Err("capability and message are required".into());
        }
        let matches = self.matching_peers(capability);
        if matches.is_empty() {
            return Err("no configured peer matches this capability".into());
        }
        let mut results = Vec::new();
        let stop = std::sync::atomic::AtomicBool::new(false);
        let next = std::sync::atomic::AtomicUsize::new(0);
        use std::sync::atomic::Ordering;
        std::thread::scope(|threads| {
            let (tx, rx) = std::sync::mpsc::channel();
            for _ in 0..matches.len().min(6) {
                let tx = tx.clone();
                let peers = &matches;
                let stop = &stop;
                let next = &next;
                threads.spawn(move || {
                    while !stop.load(Ordering::Acquire) {
                        let Some(&peer) = peers.get(next.fetch_add(1, Ordering::Relaxed)) else {
                            break;
                        };
                        let result = self
                            .call(peer, message, context)
                            .map(|v| text(&v["reply"]).to_owned());
                        if mode == "first" && result.is_ok() && stop.swap(true, Ordering::AcqRel) {
                            break;
                        }
                        if tx.send((peer, result)).is_err() {
                            break;
                        }
                    }
                });
            }
            drop(tx);
            results.extend(rx);
        });
        results.sort_by_key(|(peer, _)| *peer);
        if matches!(mode, "first" | "best") {
            let mut best = None;
            for (peer, reply) in &results {
                if let Ok(s) = reply {
                    if best.is_none_or(|(_, prior): (&str, &String)| {
                        prior.chars().count() < s.chars().count()
                    }) {
                        best = Some((*peer, s));
                    }
                }
            }
            return best
                .map(|(name, s)| format!("[{mode}: {name}]\n{s}"))
                .ok_or_else(|| "All peers failed".into());
        }
        let mut out = format!("Orchestrated '{capability}' to {} peer(s):", matches.len());
        for (name, s) in results {
            out += &format!(
                "\n\n--- {name} ---\n{}",
                s.as_deref().unwrap_or("Error: peer failed")
            );
        }
        Ok(out)
    }
}

pub fn a2a_history(
    journal: &super::protocol::Journal,
    scope: &super::protocol::Scope,
    context: &str,
    limit: usize,
) -> Result<String, String> {
    let messages = journal.load_conversation(scope, context, limit.clamp(1, 200))?;
    if messages.is_empty() {
        return Ok(format!(
            "No persisted conversation for context '{context}'."
        ));
    }
    let mut out = format!("Conversation {context} (last {} messages):", messages.len());
    for row in messages {
        let body = text(&row["text"]).trim();
        let mut clipped = body.chars().take(1000).collect::<String>();
        if body.chars().count() > 1000 {
            clipped.push('…');
        }
        out += &format!("\n[{}] {clipped}", text(&row["role"]));
    }
    Ok(out)
}
pub fn a2a_list(
    journal: &super::protocol::Journal,
    scope: &super::protocol::Scope,
) -> Result<Vec<String>, String> {
    journal.list_conversations(scope)
}

crate::hermes_cli::config::readers! {
    Cfg {
        a2a_agents,
        platforms_a2a ["platforms", "a2a"],
    }
    A2aCfg {
        enabled,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Entry {
        capabilities => [],
        tenant => "",
        url => "",
    }
    Resp {
        result => {},
    }
    Result {
        artifacts => [],
        status => {},
    }
}

pub const DEFAULT_TIMEOUT: usize = 120;
pub const ORCHESTRATE_MAX_WORKERS: usize = 6;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Caps {
        push_notifications ["pushNotifications"],
        streaming,
    }
    Cfg {
        platforms || {},
    }
}

crate::native::inputs::required! {
    Resp {
        error,
    }
    RpcBody {
        id,
        params,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Resp {
        error ["error"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Args {
        agent_or_agent_name_or_name ["agent", "agent_name", "name"],
        context_id_or_contextid ["context_id", "contextId"],
        message_or_task ["message", "task"],
        message_or_text_or_task ["message", "text", "task"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    A2aCfg {
        enabled,
    }
    Args {
        agent,
        agent_name,
        capability || "",
        limit || 50,
        message,
        mode || "all",
        name || "",
        task || "",
        text,
        url || "",
    }
    Card {
        capabilities => {},
        description => "",
        security,
        skills => [],
        supported_interfaces ["supportedInterfaces"] => [],
    }
    Cfg {
        a2a_agents,
    }
    Iface {
        protocol_binding ["protocolBinding"],
        url,
    }
    Payload {
        status || {},
    }
    Peer {
        tenant || "",
    }
}

crate::native::inputs::assign! {
    Parameters {
        set_required ["required"],
    }
}

crate::native::inputs::checks! {
    Cfg {
        has_a2a_agents ["a2a_agents"] truthy,
    }
    Iface {
        protocol_binding_is_jsonrpc ["protocolBinding"] eq => "JSONRPC",
    }
}

crate::native::inputs::normalized! {
    Args {
        capability_strip ["capability"] trim true true => "",
        mode_strip_lower ["mode"] trim_lower true true => "all",
        name_strip ["name"] trim false true => "",
        task_strip ["task"] trim false true => "",
        url_strip ["url"] trim true true => "",
    }
}
