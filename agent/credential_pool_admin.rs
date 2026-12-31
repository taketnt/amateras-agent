use super::credential_pool::entries::Entry;
pub fn reset_status(entry: &mut Entry, now: f64) {
    entry.status = 0;
    entry.status_at = None;
    entry.reset = None;
    entry.dead = false;
    entry.exhausted = false;
    entry.strikes = 0;
    entry.last_strike = None;
    entry.billing = false;
    entry.unverified = false;
    entry.kind = None;
    entry.models = Default::default();
    entry.cleared = Some(now)
}

crate::native::failure::named! {
    CredentialNotSavedError: ["RuntimeError", "Exception"],
}
