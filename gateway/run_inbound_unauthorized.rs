//! Compose replies for the authenticated adapter. No message is sent here.
use super::{
    pairing::{PairingStore, ALPHABET, CODE_LENGTH, CODE_TTL_SECONDS},
    platform_adapter::HomeChat,
    platform_env::authz_field,
    platform_registry::SUPPORTED,
};
use std::collections::VecDeque;
fn supported(s: &str) -> bool {
    SUPPORTED.contains(&s) && s != "api_server"
}
fn safe(s: &str) -> String {
    s.chars().filter(|c|!(c.is_control()||"@<>[]()\x60*_~#|\\&".contains(*c)||matches!(*c,'\u{200b}'..='\u{200f}'|'\u{2028}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))).take(64).collect::<String>().trim().to_owned()
}
pub fn pairing_profile_arg(store: &PairingStore) -> Option<String> {
    let profile = store.profile();
    if profile == "default" {
        return Some(String::new());
    }
    if profile.is_empty()
        || profile.starts_with('-')
        || !profile
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c))
    {
        return None;
    }
    Some(format!("-p {profile} "))
}
pub fn pairing_code_reply(platform: &str, code: &str, store: &PairingStore) -> Option<String> {
    if !supported(platform)
        || code.len() != CODE_LENGTH
        || !code.bytes().all(|c| ALPHABET.contains(&c))
    {
        return None;
    }
    let profile = pairing_profile_arg(store)?;
    let hours = (CODE_TTL_SECONDS / 3600).max(1);
    Some(format!("ペアリングコード {code}（有効期間 {hours} 時間）\n管理者に承認を依頼してください。\namateras {profile}pairing approve {platform} {code}"))
}
pub fn pairing_rate_limited_reply() -> &'static str {
    "ペアリングの申請上限に達しました。時間をおいて再試行してください。"
}
pub fn unauthorized_owner_hint(platform: &str, user: &str, name: &str) -> Option<String> {
    if !supported(platform) || user.trim().is_empty() {
        return None;
    }
    let label = safe(name);
    let id = safe(user);
    let who = if label.is_empty() {
        id
    } else {
        format!("{label} ({id})")
    };
    let var = authz_field(platform, "allowed_users_env", None);
    let key = var
        .as_ref()
        .and_then(|v| v.as_str())
        .unwrap_or("許可リスト");
    Some(format!("{platform} で未承認の送信者 {who} から受信しました。対象プロファイルの {key} を確認してください。"))
}
/// One notifier per transport profile.
pub struct UnauthorizedOwnerNotifier {
    seen: VecDeque<(String, String)>,
    max_seen: usize,
}
impl Default for UnauthorizedOwnerNotifier {
    fn default() -> Self {
        Self::new(2048)
    }
}
impl UnauthorizedOwnerNotifier {
    pub fn new(max_seen: usize) -> Self {
        Self {
            seen: VecDeque::new(),
            max_seen: max_seen.max(1),
        }
    }
    pub fn first_time(&mut self, platform: &str, user: &str) -> bool {
        let key = (platform.to_owned(), user.to_owned());
        let index = self.seen.iter().position(|v| v == &key);
        if let Some(i) = index {
            self.seen.remove(i);
        }
        self.seen.push_back(key);
        if self.seen.len() > self.max_seen {
            self.seen.pop_front();
        }
        index.is_none()
    }
    pub fn notification(
        &mut self,
        platform: &str,
        source_chat: &str,
        user: &str,
        name: &str,
        home_platform: &str,
        home: &HomeChat,
    ) -> Option<String> {
        if platform != home_platform
            || source_chat == home.chat_id
            || home.chat_id.trim().is_empty()
            || source_chat.trim().is_empty()
        {
            return None;
        }
        let hint = unauthorized_owner_hint(platform, user, name)?;
        self.first_time(platform, user)
            .then(|| format!("⚠️ {hint}"))
    }
}
