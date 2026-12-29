//! Resolve against the owning profile before enqueue and again before delivery.
pub trait HandoffProfile {
    type Home;
    fn known(&self, platform: &str) -> bool;
    fn enabled(&self, platform: &str) -> bool;
    fn active_relay_fronts(&self, platform: &str) -> bool;
    fn home(&self, platform: &str) -> Option<(&str, &Self::Home)>;
}
#[derive(Debug, Eq, PartialEq)]
pub struct HandoffTargetError {
    pub reason: &'static str,
    pub platform: String,
}
pub fn resolve_handoff_home<'a, P: HandoffProfile>(
    profile: &'a P,
    platform: &str,
) -> Result<&'a P::Home, HandoffTargetError> {
    let error = |reason| HandoffTargetError {
        reason,
        platform: platform.into(),
    };
    if !profile.known(platform) {
        return Err(error("unknown_platform"));
    }
    if !profile.enabled(platform) && !profile.active_relay_fronts(platform) {
        return Err(error("platform_not_enabled"));
    }
    profile
        .home(platform)
        .filter(|(chat, _)| !chat.is_empty())
        .map(|(_, home)| home)
        .ok_or_else(|| error("no_home_channel"))
}
