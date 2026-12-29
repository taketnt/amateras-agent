//! Profile-scoped local vault interaction. No remote form or credential value.
use super::session_secret_prompt::{LocalAction, LocalPrompt, LocalPromptHost, Operation, Outcome};
use crate::plugins::secret_store::__init__::{Catalog, ProviderSelection};
pub const UNLOCK_TIMEOUT_S: u64 = 120;
pub const SAVE_LOGIN_TIMEOUT_S: u64 = 180;
pub const CODE_TIMEOUT_S: u64 = 180;
pub trait VaultHost: LocalPromptHost {
    fn provider_matches(&self, action: &LocalAction, provider: &ProviderSelection) -> bool;
    fn release_session(&mut self, profile: &str, session: &str);
}
pub fn release_unlocks(host: &mut impl VaultHost, profile: &str, session: &str) {
    if !profile.is_empty() && !session.is_empty() {
        host.release_session(profile, session)
    }
}
pub fn vault_prompt_scope(
    ctx: &LocalPrompt<'_>,
    host: &mut impl VaultHost,
    catalog: &impl Catalog,
    provider: &ProviderSelection,
) -> Outcome {
    let action = ctx.action;
    let timeout = match action.operation {
        Operation::UnlockVault => UNLOCK_TIMEOUT_S,
        Operation::SaveLogin => SAVE_LOGIN_TIMEOUT_S,
        Operation::ConfirmCode => CODE_TIMEOUT_S,
        _ => return Outcome::Unavailable,
    };
    if !ctx.bound(action.operation)
        || provider.recheck(catalog).is_err()
        || !host.provider_matches(action, provider)
    {
        return Outcome::Unavailable;
    }
    let state = ctx.run(host, action.operation, timeout);
    if state != Outcome::Completed
        || provider.recheck(catalog).is_err()
        || !host.provider_matches(action, provider)
    {
        if action.operation == Operation::UnlockVault {
            release_unlocks(host, &action.profile, &action.session)
        }
        if state == Outcome::Completed {
            return Outcome::Unavailable;
        }
    }
    state
}
