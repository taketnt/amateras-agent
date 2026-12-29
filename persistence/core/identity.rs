//! Opaque identifiers and keyset pagination shared across persistence backends.
use std::fmt;
use std::num::NonZeroUsize;

pub type JsonValue = serde_json::Value;

macro_rules! string_id {
    ($name:ident) => {
        #[derive(Clone, Debug, PartialEq, Eq, Hash)]
        pub struct $name(pub String);

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

string_id!(SessionId);
string_id!(DelegationId);
string_id!(ClaimToken);
string_id!(ContinuationToken);

/// Stable message anchor, without density or monotonicity guarantees.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct MessageId(pub i64);

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageRequest {
    pub limit: NonZeroUsize,
    pub cursor: Option<ContinuationToken>,
}

impl PageRequest {
    pub fn new(limit: i64, cursor: Option<ContinuationToken>) -> Result<Self, String> {
        if limit < 1 {
            return Err(format!("PageRequest.limit must be >= 1, got {limit}"));
        }
        let limit = usize::try_from(limit)
            .ok()
            .and_then(NonZeroUsize::new)
            .ok_or_else(|| format!("PageRequest.limit exceeds platform capacity, got {limit}"))?;
        Ok(Self { limit, cursor })
    }
}

/// An absent continuation means this page exhausts the result set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page<T> {
    pub items: Vec<T>,
    pub continuation: Option<ContinuationToken>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_requires_positive_limit_and_preserves_opaque_cursor() {
        for n in [-1, 0] {
            assert_eq!(
                PageRequest::new(n, None).unwrap_err(),
                format!("PageRequest.limit must be >= 1, got {n}")
            );
        }
        let page = Page {
            items: vec![MessageId(128), MessageId(3)],
            continuation: Some(ContinuationToken::from("opaque:日本語==")),
        };
        let next = PageRequest::new(1, page.continuation).unwrap();
        assert_eq!(next.limit.get(), 1);
        assert_eq!(next.cursor.unwrap().to_string(), "opaque:日本語==");
    }
}
