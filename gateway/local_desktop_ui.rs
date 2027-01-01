//! Optional local viewer request lifetimes. No renderer, device reads or callback invocation.
use super::session_server_requests::{Scope, Viewer};
use std::time::{Duration, Instant};
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Method {
    TerminalRead,
    PreviewRead,
    PreviewAct,
    WindowRead,
    ThemeApply,
    ThemePick,
    Tour,
}
impl Method {
    pub fn name(self) -> &'static str {
        match self {
            Self::TerminalRead => "terminal.read",
            Self::PreviewRead => "preview.read",
            Self::PreviewAct => "preview.act",
            Self::WindowRead => "window.read",
            Self::ThemeApply => "theme.apply",
            Self::ThemePick => "theme.pick",
            Self::Tour => "tour",
        }
    }
}
pub struct Pending {
    pub method: Method,
    pub timeout: Duration,
    pub replay: bool,
    scope: Scope,
    transport: u64,
    serial: u64,
    started: Instant,
}
pub struct LocalBridge {
    scope: Scope,
    transport: u64,
    serial: u64,
    active: bool,
    preview_answered: bool,
    preview_retry: Option<Instant>,
    tour_answered: Option<bool>,
}
impl LocalBridge {
    pub fn wire(viewer: &Viewer<'_>, local: bool) -> Option<Self> {
        if !local
            || !viewer.respond
            || !viewer.attached
            || viewer.scope.session.is_empty()
            || viewer.scope.profile.is_empty()
        {
            return None;
        }
        Some(Self {
            scope: viewer.scope.clone(),
            transport: viewer.transport,
            serial: 0,
            active: true,
            preview_answered: false,
            preview_retry: None,
            tour_answered: None,
        })
    }
    fn matches(&self, viewer: &Viewer<'_>) -> bool {
        self.active
            && viewer.respond
            && viewer.attached
            && self.scope == *viewer.scope
            && self.transport == viewer.transport
    }
    pub fn plan(
        &mut self,
        viewer: &Viewer<'_>,
        method: Method,
        now: Instant,
        authorized: impl FnOnce(&Scope, Method) -> bool,
    ) -> Option<Pending> {
        if !self.matches(viewer) || !authorized(&self.scope, method) {
            return None;
        }
        let seconds = match method {
            Method::TerminalRead | Method::WindowRead => 30,
            Method::PreviewRead => 45,
            Method::ThemeApply => 15,
            Method::ThemePick => 300,
            Method::Tour => match self.tour_answered {
                Some(false) => return None,
                Some(true) => 45,
                None => 10,
            },
            Method::PreviewAct if self.preview_answered => 45,
            Method::PreviewAct => {
                if self.preview_retry.is_some_and(|t| now < t) {
                    return None;
                }
                if self.preview_retry.is_some() {
                    self.preview_retry = now.checked_add(Duration::from_secs(30));
                }
                10
            }
        };
        self.serial = self.serial.checked_add(1)?;
        Some(Pending {
            scope: self.scope.clone(),
            transport: self.transport,
            serial: self.serial,
            started: now,
            method,
            timeout: Duration::from_secs(seconds),
            replay: false,
        })
    }
    pub fn settle(
        &mut self,
        viewer: &Viewer<'_>,
        pending: Pending,
        now: Instant,
        answered: bool,
        interrupted: bool,
    ) -> bool {
        if !self.matches(viewer)
            || pending.serial != self.serial
            || pending.scope != self.scope
            || pending.transport != self.transport
            || interrupted
        {
            return false;
        }
        let ok = answered
            && now
                .checked_duration_since(pending.started)
                .is_some_and(|d| d <= pending.timeout);
        match pending.method {
            Method::PreviewAct if ok => {
                self.preview_answered = true;
                self.preview_retry = None;
            }
            Method::PreviewAct if !self.preview_answered => {
                self.preview_retry = now.checked_add(Duration::from_secs(30))
            }
            Method::Tour if self.tour_answered != Some(true) => self.tour_answered = Some(ok),
            _ => {}
        }
        ok
    }
    pub fn release(&mut self) {
        self.active = false;
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        picked,
        said,
    }
    Snapshot {
        settled_at,
    }
}

pub const TERMINAL_READ_TIMEOUT_S: usize = 30;
pub const PREVIEW_READ_TIMEOUT_S: usize = 45;
pub const WINDOW_READ_TIMEOUT_S: usize = 30;
pub const PREVIEW_ACTION_TIMEOUT_S: usize = 45;
pub const PREVIEW_ACTION_PROBE_TIMEOUT_S: usize = 10;
pub const PREVIEW_ACTION_REPROBE_COOLDOWN_S: usize = 30;
pub const THEME_TIMEOUT_S: usize = 15;
pub const THEME_PICK_TIMEOUT_S: usize = 300;
pub const TOUR_TIMEOUT_S: usize = 45;
pub const TOUR_PROBE_TIMEOUT_S: usize = 10;

crate::native::inputs::required! {
    Result {
        picked,
        said,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Payload {
        picker ["picker"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Bridge {
        retry_at => 0,
        state,
    }
}

crate::native::inputs::assign! {
    Bridge {
        set_retry_at ["retry_at"],
        set_state ["state"],
    }
}

crate::native::inputs::checks! {
    Bridge {
        state_is_not_answered ["state"] ne => "answered",
    }
    Snapshot {
        settled_at_is_not_null ["settled_at"] ne => null,
    }
}
