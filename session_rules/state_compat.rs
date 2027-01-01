//! Compare the features actually present in a saved state with a reader's support.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub const FEATURE_MARKER_PREFIX: &str = "state_compat.feature.v1.";
pub const WRITER_KEY: &str = "state_compat.writer.v1";
pub const REFUSAL_REASON: &str = "incompatible_saved_state";
pub const STATE_FEATURES: [&str; 10] = [
    "worker_execution",
    "worker_receipt",
    "admission_pending",
    "admission_unknown",
    "async_delegation",
    "resumable_subagent",
    "terminal_worker",
    "deferred_pick",
    "queued_replacement",
    "viewer_close",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompatStatus {
    Compatible,
    IncompatibleDowngrade,
    IncompatibleUpgrade,
    Unverified,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateRelease {
    pub version: String,
    pub schema_version: i64,
    pub features: BTreeSet<String>,
}
impl StateRelease {
    pub fn to_record(&self) -> Value {
        json!({"version":self.version,"schema_version":self.schema_version,"features":self.features})
    }
}
pub fn release_for(schema_version: i64, features: BTreeSet<String>) -> StateRelease {
    let joined = features
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(",");
    let digest = format!("{:x}", Sha256::digest(joined.as_bytes()));
    StateRelease {
        version: format!("state-{schema_version}+{}", &digest[..8]),
        schema_version,
        features,
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct CompatVerdict {
    pub source_version: String,
    pub target_version: String,
    pub status: CompatStatus,
    pub blocking_features: Vec<String>,
    pub reason: String,
}
pub fn declared_features<'a>(keys: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    keys.into_iter()
        .filter_map(|key| key.strip_prefix(FEATURE_MARKER_PREFIX))
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
        .collect()
}
pub fn parse_writer_record(
    raw: Option<&[u8]>,
    schema_version: Option<i64>,
) -> Option<StateRelease> {
    let Some(bytes) = raw else {
        return Some(StateRelease {
            version: "unrecorded".into(),
            schema_version: schema_version.unwrap_or(0),
            features: BTreeSet::new(),
        });
    };
    let v: Value = serde_json::from_slice(bytes).ok()?;
    Some(StateRelease {
        version: v["version"].as_str()?.into(),
        schema_version: v["schema_version"].as_i64()?,
        features: v["features"]
            .as_array()?
            .iter()
            .map(|f| f.as_str().map(str::to_owned))
            .collect::<Option<_>>()?,
    })
}
pub fn assess_state_compatibility(
    declared: &BTreeSet<String>,
    source: Option<&StateRelease>,
    target: &StateRelease,
) -> CompatVerdict {
    let Some(source) = source else {
        return CompatVerdict {
            source_version: "unreadable".into(),
            target_version: target.version.clone(),
            status: CompatStatus::Unverified,
            blocking_features: vec![],
            reason: format!("saved state could not be read: {WRITER_KEY}"),
        };
    };
    let blocked: Vec<_> = declared.difference(&target.features).cloned().collect();
    let (status, reason) = if blocked.is_empty() {
        (
            CompatStatus::Compatible,
            format!("{} reads every saved-state feature in use", target.version),
        )
    } else {
        let direction = match target.schema_version.cmp(&source.schema_version) {
            std::cmp::Ordering::Less => CompatStatus::IncompatibleDowngrade,
            std::cmp::Ordering::Greater => CompatStatus::IncompatibleUpgrade,
            std::cmp::Ordering::Equal => CompatStatus::Unverified,
        };
        (
            direction,
            format!(
                "{} cannot read saved state in use: {}",
                target.version,
                blocked.join(", ")
            ),
        )
    };
    CompatVerdict {
        source_version: source.version.clone(),
        target_version: target.version.clone(),
        status,
        blocking_features: blocked,
        reason,
    }
}
pub fn require_compatible(verdict: CompatVerdict) -> Result<CompatVerdict, CompatVerdict> {
    if verdict.status == CompatStatus::Compatible {
        Ok(verdict)
    } else {
        Err(verdict)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    StateRelease {
        version,
        schema_version,
        features,
    }
}

crate::native::records::labels! {
    CompatStatus {
        Compatible => "compatible",
        IncompatibleDowngrade => "incompatible_downgrade",
        IncompatibleUpgrade => "incompatible_upgrade",
        Unverified => "unverified",
    }
}

crate::native::inputs::required! {
    Record {
        features,
        schema_version,
        version,
    }
}
