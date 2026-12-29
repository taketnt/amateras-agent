//! Local observations only. A revoked instance cannot be re-enabled.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum RelayAuthLifecycle {
    #[default]
    Missing,
    Ready,
    Revoked,
}
impl RelayAuthLifecycle {
    pub fn observe(
        &mut self,
        present: bool,
        revoked: bool,
        notify: impl FnOnce(&'static str),
    ) -> bool {
        if *self == Self::Revoked {
            return false;
        }
        if revoked {
            *self = Self::Revoked;
            notify("relay_disabled");
        } else if present {
            *self = Self::Ready;
        } else {
            *self = Self::Missing;
        }
        *self == Self::Ready
    }
    pub fn fatal_error(&self) -> Option<(&'static str, bool)> {
        match self {
            Self::Missing => Some(("relay_credentials_missing", true)),
            Self::Revoked => Some(("relay_disabled", false)),
            Self::Ready => None,
        }
    }
}
