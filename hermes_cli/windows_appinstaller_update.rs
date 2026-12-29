//! Windows App Installer result mapping. The caller supplies already observed facts.
use serde_json::{json, Value};

pub const NO_PACKAGE_IDENTITY_HRESULT: i32 = -2147009196;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    NoUpdates,
    Available,
    Required,
    Unknown,
}

pub enum Observation<'a> {
    Unavailable,
    IdentityFailed(i32),
    NoInstallerSource,
    CheckFailed,
    Checked {
        availability: Availability,
        source_uri: &'a str,
    },
}

fn safe_source(source: &str) -> Option<&str> {
    let authority = source.strip_prefix("https://")?.split('/').next()?;
    if authority.is_empty()
        || source.contains(['@', '?', '#', '\\'])
        || source.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return None;
    }
    Some(source)
}

/// Return the app-installer CLI exit status and machine-readable output.
/// Never echo exception text or credential-bearing registration URIs.
pub fn result(observation: Observation<'_>) -> (i32, Value) {
    match observation {
        Observation::IdentityFailed(NO_PACKAGE_IDENTITY_HRESULT) => {
            (0, json!({"available":false,"reason":"not-packaged"}))
        }
        Observation::IdentityFailed(_) => (
            1,
            json!({"available":null,"error":"package identity failed"}),
        ),
        Observation::Unavailable => (1, json!({"available":null,"error":"WinRT unavailable"})),
        Observation::NoInstallerSource => (
            1,
            json!({"available":null,"reason":"no-app-installer-source",
            "error":"No App Installer update source is registered."}),
        ),
        Observation::CheckFailed => (1, json!({"available":null,"error":"check failed"})),
        Observation::Checked {
            availability,
            source_uri,
        } => {
            let (available, label) = match availability {
                Availability::NoUpdates => (false, "NO_UPDATES"),
                Availability::Available => (true, "AVAILABLE"),
                Availability::Required => (true, "REQUIRED"),
                Availability::Unknown => {
                    return (1, json!({"available":null,"error":"availability unknown"}))
                }
            };
            (
                if available { 2 } else { 0 },
                json!({
                    "available":available,"availability":label,"source_uri":safe_source(source_uri)
                }),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn not_packaged_differs_from_failed_identity() {
        assert_eq!(
            result(Observation::IdentityFailed(NO_PACKAGE_IDENTITY_HRESULT)).0,
            0
        );
        assert_eq!(result(Observation::IdentityFailed(1)).0, 1);
    }

    #[test]
    fn required_does_not_install_or_expose_query() {
        let (code, report) = result(Observation::Checked {
            availability: Availability::Required,
            source_uri: "https://example.invalid/file?hidden",
        });
        assert_eq!(code, 2);
        assert!(report["source_uri"].is_null());
    }
}
