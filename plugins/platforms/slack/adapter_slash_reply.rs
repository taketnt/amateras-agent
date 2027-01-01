//! Keep each private reply bound to its invocation. No credentials or transport URLs are stored.
use std::time::{Duration, Instant};

pub fn answered_privately(text: &str) -> bool {
    text.starts_with('/')
}

pub fn queued_text_is_private(text: &str) -> bool {
    answered_privately(text) || text.starts_with('[')
}

#[derive(Debug, PartialEq, Eq)]
pub enum PrivateReply<'a> {
    ReplaceDirectAck,
    Invocation(&'a str),
    Ephemeral(&'a str),
    DirectMessage(&'a str),
}

/// The host passes the same owner to a command's follow-ups. Unrelated tasks have no owner.
pub struct ReplyOwner {
    team: String,
    channel: String,
    user: String,
    created: Instant,
    dm_attempted: bool,
    restored: bool,
    late: bool,
}

impl ReplyOwner {
    pub fn new(team: &str, channel: &str, user: &str) -> Option<Self> {
        if [team, channel, user].iter().any(|v| v.trim().is_empty()) {
            return None;
        }
        Some(Self {
            team: team.into(),
            channel: channel.into(),
            user: user.into(),
            created: Instant::now(),
            dm_attempted: false,
            restored: false,
            late: false,
        })
    }
    /// After restart the interaction URL is gone. A direct chat is already private.
    pub fn later_reply_owner(
        team: &str,
        channel: &str,
        user: &str,
        internal: bool,
    ) -> Option<Self> {
        if channel.starts_with('D') {
            return None;
        }
        Some(Self {
            restored: true,
            late: internal,
            ..Self::new(team, channel, user)?
        })
    }

    pub fn private_channel_asker(&self, team: &str, channel: &str) -> Option<&str> {
        (channel == self.channel && team == self.team && !channel.starts_with('D'))
            .then_some(&self.user)
    }

    /// A scope error must never be retried as a public channel post.
    pub fn slash_reply_owner(
        &mut self,
        team: &str,
        channel: &str,
    ) -> Result<Option<PrivateReply<'_>>, &'static str> {
        self.route(team, channel, self.created.elapsed())
    }
    fn route(
        &mut self,
        team: &str,
        channel: &str,
        age: Duration,
    ) -> Result<Option<PrivateReply<'_>>, &'static str> {
        if self.team != team || self.channel != channel {
            return Err("private reply scope mismatch");
        }
        if channel.starts_with('D') {
            if self.dm_attempted || age > Duration::from_secs(120) {
                return Ok(None);
            }
            self.dm_attempted = true;
            return Ok(Some(PrivateReply::ReplaceDirectAck));
        }
        Ok(Some(if self.late {
            PrivateReply::DirectMessage(&self.user)
        } else if self.restored {
            PrivateReply::Ephemeral(&self.user)
        } else {
            PrivateReply::Invocation(&self.user)
        }))
    }
}

pub const DM_REPLACE_TTL: f64 = 120.0;

crate::native::inputs::required! {
    Ctx {
        channel_id,
        dm_attempted,
        team_id,
        ts,
    }
}

crate::native::inputs::assign! {
    Ctx {
        set_dm_attempted ["dm_attempted"] => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_dm_replacement_has_a_deadline() {
        let mut owner = ReplyOwner::new("T", "D1", "U").unwrap();
        assert_eq!(
            owner.route("T", "D1", Duration::from_millis(120001)),
            Ok(None)
        );
        let mut owner = ReplyOwner::new("T", "D1", "U").unwrap();
        assert_eq!(
            owner.route("T", "D1", Duration::from_secs(120)),
            Ok(Some(PrivateReply::ReplaceDirectAck))
        );
        assert_eq!(owner.route("T", "D1", Duration::from_secs(120)), Ok(None));
    }
}
