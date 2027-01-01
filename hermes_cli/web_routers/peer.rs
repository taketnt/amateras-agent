use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/peer/{path:path}", "peer_forward")
        .router("peer")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("POST", "/api/peer/{path:path}", "peer_forward")
        .router("peer")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("PATCH", "/api/peer/{path:path}", "peer_forward")
        .router("peer")
        .params(&[Param::new("path", Kind::Str, true)]),
    Route::new("DELETE", "/api/peer/{path:path}", "peer_forward")
        .router("peer")
        .params(&[Param::new("path", Kind::Str, true)]),
];

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Permission {
    Message,
    Control,
    Files,
}
const PERMISSIONS: &[(&str, &str, Permission)] = &[
    ("GET", "health", Permission::Message),
    ("GET", "v1/health", Permission::Message),
    ("GET", "v1/capabilities", Permission::Message),
    ("GET", "api/sessions", Permission::Message),
    ("POST", "api/sessions", Permission::Message),
    ("GET", "api/sessions/*", Permission::Message),
    ("POST", "api/sessions/*/chat", Permission::Message),
    ("POST", "api/sessions/*/chat/stream", Permission::Message),
    ("POST", "v1/runs", Permission::Message),
    ("GET", "v1/runs/*", Permission::Message),
    ("GET", "v1/runs/*/events", Permission::Message),
    ("POST", "v1/runs/*/stop", Permission::Message),
    ("POST", "v1/runs/*/steer", Permission::Control),
    ("POST", "v1/runs/*/approval", Permission::Control),
    ("POST", "v1/runs/*/clarify", Permission::Control),
    ("POST", "v1/runs/*/resolve-unknown", Permission::Control),
    ("PATCH", "api/sessions/*", Permission::Control),
    ("DELETE", "api/sessions/*", Permission::Control),
    ("GET", "api/sessions/*/messages", Permission::Control),
    ("GET", "api/sessions/*/messages/*", Permission::Control),
    ("POST", "api/sessions/*/fork", Permission::Control),
    ("POST", "api/sessions/*/model", Permission::Control),
    ("GET", "api/jobs", Permission::Control),
    ("POST", "api/jobs", Permission::Control),
    ("GET", "api/jobs/*", Permission::Control),
    ("PATCH", "api/jobs/*", Permission::Control),
    ("DELETE", "api/jobs/*", Permission::Control),
    ("POST", "api/jobs/*/pause", Permission::Control),
    ("POST", "api/jobs/*/resume", Permission::Control),
    ("POST", "api/jobs/*/run", Permission::Control),
    ("GET", "api/model/options", Permission::Control),
    ("GET", "v1/models", Permission::Control),
    ("GET", "v1/skills", Permission::Control),
    ("GET", "v1/toolsets", Permission::Control),
    ("POST", "v1/chat/completions", Permission::Control),
    ("POST", "v1/responses", Permission::Control),
    ("GET", "v1/responses/*", Permission::Control),
    ("DELETE", "v1/responses/*", Permission::Control),
];
pub fn target<'a>(method: &str, path: &'a str) -> Option<(Option<&'a str>, Permission)> {
    let (profile, tail) = if let Some(s) = path.strip_prefix("p/") {
        let (name, rest) = s.split_once('/')?;
        (Some(name), rest)
    } else {
        (None, path)
    };
    if path.split('/').any(|s| matches!(s, "" | "." | "..")) {
        return None;
    }
    if matches!(method, "GET" | "POST") && (tail == "files" || tail.starts_with("files/")) {
        return Some((profile, Permission::Files));
    }
    PERMISSIONS.iter().find_map(|(verb, pattern, permission)| {
        (*verb == method && matches_path(pattern, tail)).then_some((profile, *permission))
    })
}
pub(super) fn matches_path(pattern: &str, path: &str) -> bool {
    let mut segments = path.split('/');
    for p in pattern.split('/') {
        let Some(s) = segments.next() else {
            return false;
        };
        if s.is_empty() || (p != "*" && p != s) {
            return false;
        }
    }
    segments.next().is_none()
}

pub fn matches_body_headers(value: &str) -> bool {
    matches!(
        value,
        "content-length" | "content-type" | "content-encoding"
    )
}

crate::native::inputs::fields! {
    Body {
        session_id,
        title || "",
    }
}

pub const MAX_BODY_BYTES: usize = 10_000_000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Scope {
        path => "",
        raw_path,
    }
}

crate::native::inputs::normalized! {
    Body {
        title_strip ["title"] trim true true => "",
    }
}
