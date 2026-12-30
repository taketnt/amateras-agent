#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetState {
    Pending,
    Initiated,
    Connected,
    Skipped,
    Failed,
    Expired,
    NotConnected,
}
impl TargetState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Initiated => "initiated",
            Self::Connected => "connected",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
            Self::Expired => "expired",
            Self::NotConnected => "not_connected",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    User,
    BackendWatcher,
    Clock,
}
impl Actor {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::BackendWatcher => "backend_watcher",
            Self::Clock => "clock",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettleReason {
    AllResolved,
    Continue,
    Deadline,
    Interrupt,
}
impl SettleReason {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllResolved => "all_resolved",
            Self::Continue => "continue",
            Self::Deadline => "deadline",
            Self::Interrupt => "interrupt",
        }
    }
}
pub const KINDS: &[&str] = &["connector", "mcp", "plugin", "skill"];
pub fn resolves(kind: &str, state: TargetState) -> bool {
    use TargetState::*;
    matches!(state, Connected | Skipped) || state == Failed && matches!(kind, "plugin" | "skill")
}
pub fn allowed(kind: &str, current: TargetState, to: TargetState) -> Option<Actor> {
    use TargetState::*;
    if !KINDS.contains(&kind) {
        return None;
    }
    match (current, to) {
        (Pending, Initiated | Failed) | (Initiated, Connected | Failed) => {
            Some(Actor::BackendWatcher)
        }
        (Pending | Initiated | Failed, Skipped) | (Failed, Initiated) => Some(Actor::User),
        (Initiated, Expired) if kind == "connector" => Some(Actor::Clock),
        (Expired, Skipped | Initiated) if kind == "connector" => Some(Actor::User),
        _ => None,
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use TargetState::*;
    #[test]
    fn failed_plugin_is_resolved_but_retryable() {
        assert!(resolves("plugin", Failed));
        assert!(!resolves("mcp", Failed));
        assert_eq!(allowed("plugin", Failed, Initiated), Some(Actor::User));
    }
    #[test]
    fn expiry_only_for_connectors() {
        assert_eq!(allowed("connector", Initiated, Expired), Some(Actor::Clock));
        assert_eq!(allowed("mcp", Initiated, Expired), None);
    }
}

#[cfg(test)]
mod compatibility_tests {
    use super::*;
    #[test]
    fn transition_counts() {
        use TargetState::*;
        let states = [
            Pending,
            Initiated,
            Connected,
            Skipped,
            Failed,
            Expired,
            NotConnected,
        ];
        for &kind in KINDS {
            let mut edges = 0;
            for from in states {
                assert_eq!(
                    resolves(kind, from),
                    matches!(from, Connected | Skipped)
                        || matches!(kind, "plugin" | "skill") && from == Failed
                );
                for to in states {
                    if let Some(actor) = allowed(kind, from, to) {
                        edges += 1;
                        assert_eq!(
                            actor,
                            if to == Expired {
                                Actor::Clock
                            } else if to == Skipped || matches!(from, Failed | Expired) {
                                Actor::User
                            } else {
                                Actor::BackendWatcher
                            }
                        );
                    }
                }
            }
            assert_eq!(edges, if kind == "connector" { 11 } else { 8 });
        }
        assert_eq!(allowed("other", Pending, Initiated), None);
    }
}
