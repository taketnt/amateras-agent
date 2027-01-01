//! Storage instants retain the original epoch precision, including fractions
//! smaller than a microsecond. A damaged timestamp affects only its own cell.
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RowVisibility {
    Active,
    Rewound,
    CompactionArchived,
}

impl RowVisibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Rewound => "rewound",
            Self::CompactionArchived => "compaction_archived",
        }
    }
}

impl std::str::FromStr for RowVisibility {
    type Err = &'static str;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "active" => Ok(Self::Active),
            "rewound" => Ok(Self::Rewound),
            "compaction_archived" => Ok(Self::CompactionArchived),
            _ => Err("unknown row visibility"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct UtcInstant(f64);

impl UtcInstant {
    pub fn timestamp(self) -> f64 {
        self.0
    }
}

pub const UNTRUSTED_INSTANT: UtcInstant = UtcInstant(0.0);

/// Wall-clock seconds since the local 1970-01-01 midnight and the observed
/// offset east of UTC at that instant. None represents a naive datetime.
#[derive(Debug, Clone, Copy)]
pub struct LocalDateTime {
    pub wall_seconds: f64,
    pub offset_seconds: Option<i32>,
}

pub fn ensure_utc(value: LocalDateTime) -> Result<UtcInstant, &'static str> {
    let offset = value
        .offset_seconds
        .ok_or("persistence timestamps must be timezone-aware; got a naive datetime")?;
    if !value.wall_seconds.is_finite() || offset.unsigned_abs() >= 86_400 {
        return Err("invalid datetime or UTC offset");
    }
    Ok(UtcInstant(value.wall_seconds - f64::from(offset)))
}

#[derive(Debug)]
pub enum StoredCell<'a> {
    Json(&'a Value),
    Epoch(f64),
    DateTime(LocalDateTime),
}

impl<'a> From<&'a Value> for StoredCell<'a> {
    fn from(value: &'a Value) -> Self {
        Self::Json(value)
    }
}

impl From<f64> for StoredCell<'_> {
    fn from(value: f64) -> Self {
        Self::Epoch(value)
    }
}

impl From<LocalDateTime> for StoredCell<'_> {
    fn from(value: LocalDateTime) -> Self {
        Self::DateTime(value)
    }
}

fn parse_seconds(s: &str) -> Option<f64> {
    let s = s.trim();
    if !s.contains('_') {
        return s.parse().ok();
    }
    // Python permits underscores only between consecutive decimal digits.
    let bytes = s.as_bytes();
    for (i, byte) in bytes.iter().enumerate() {
        if *byte == b'_'
            && (i == 0
                || i + 1 == bytes.len()
                || !bytes[i - 1].is_ascii_digit()
                || !bytes[i + 1].is_ascii_digit())
        {
            return None;
        }
    }
    s.replace('_', "").parse().ok()
}

/// Return None silently for absent cells. For damaged cells identify the row
/// in the warning so the remaining page can still be read.
pub fn stored_instant<'a>(
    value: impl Into<StoredCell<'a>>,
    session_id: Option<&str>,
    field: &str,
) -> Option<UtcInstant> {
    let value = value.into();
    let epoch = match &value {
        StoredCell::Epoch(n) => Some(*n),
        StoredCell::DateTime(dt) => ensure_utc(*dt).ok().map(UtcInstant::timestamp),
        StoredCell::Json(Value::Null) => return None,
        StoredCell::Json(Value::String(s)) if s.is_empty() => return None,
        StoredCell::Json(Value::String(s)) => parse_seconds(s),
        StoredCell::Json(Value::Bool(b)) => Some(f64::from(*b)),
        StoredCell::Json(other) => other.as_f64(),
    };
    if let Some(n) = epoch.filter(|n| (0.0..=4_200_000_000.0).contains(n)) {
        return Some(if n == 0.0 {
            UNTRUSTED_INSTANT
        } else {
            UtcInstant(n)
        });
    }
    let context = session_id
        .filter(|s| !s.is_empty())
        .map(|s| format!(" on session {s}"))
        .unwrap_or_default();
    eprintln!("WARNING: Ignoring corrupt {field} {value:?}{context}");
    None
}

crate::native::records::labels! {
    RowVisibility {
        Active => "active",
        Rewound => "rewound",
        CompactionArchived => "compaction_archived",
    }
}

pub const STORED_EPOCH_MAX: f64 = 4_200_000_000.0;

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn trust_window_preserves_submicrosecond_precision() {
        for n in [0.0, 1.123456789123, 4_200_000_000.0] {
            assert_eq!(stored_instant(n, None, "timestamp").unwrap().timestamp(), n);
        }
        assert!(stored_instant(-0.0, None, "timestamp")
            .unwrap()
            .timestamp()
            .is_sign_positive());
        for n in [-0.001, 4_200_000_001.0, f64::INFINITY, f64::NAN] {
            assert_eq!(stored_instant(n, Some("s"), "started_at"), None);
        }
    }

    #[test]
    fn stored_cells_and_visibility() {
        for v in [json!(null), json!(""), json!("NaN"), json!("_1"), json!([])] {
            assert_eq!(stored_instant(&v, None, "timestamp"), None);
        }
        assert_eq!(
            stored_instant(&json!(" 1_000.25 "), None, "timestamp")
                .unwrap()
                .timestamp(),
            1000.25
        );
        for s in ["active", "rewound", "compaction_archived"] {
            assert_eq!(s.parse::<RowVisibility>().unwrap().as_str(), s);
        }
        assert!("inactive".parse::<RowVisibility>().is_err());
    }

    #[test]
    fn timezone_awareness_is_required() {
        let local = LocalDateTime {
            wall_seconds: 32401.25,
            offset_seconds: Some(32400),
        };
        assert_eq!(
            stored_instant(local, None, "timestamp")
                .unwrap()
                .timestamp(),
            1.25
        );
        let naive = LocalDateTime {
            offset_seconds: None,
            ..local
        };
        assert!(ensure_utc(naive).is_err());
        assert_eq!(stored_instant(naive, None, "timestamp"), None);
    }
}
