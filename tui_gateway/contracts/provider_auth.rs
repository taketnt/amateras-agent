#[derive(serde::Deserialize)]
pub struct ProviderAuthChangedPayload {
    pub provider: String,
    pub provider_label: String,
    pub status: Status,
    pub cli_command: String,
    pub checked_at: f64,
    pub reason: Option<String>,
    pub detail: Option<String>,
    pub profile: Option<String>,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Healthy,
    Stale,
    Absent,
}

// Wire definitions for the supported gateway operations.
pub mod wire {

    use crate::contracts::base::{optional, required, wire_type, Shape::*};
    wire_type!(
        ProviderAuthChangedPayload,
        Object(
            &[
                required("provider", &Text),
                required("provider_label", &Text),
                required("status", &Strings(&["healthy", "stale", "absent"])),
                required("cli_command", &Text),
                required("checked_at", &Number),
                optional("reason", &Union(&[Text, Null])),
                optional("detail", &Union(&[Text, Null])),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProviderAuthRefreshParams,
        Object(
            &[
                required("provider", &Text),
                optional("profile", &Union(&[Text, Null]))
            ],
            false
        )
    );
    wire_type!(
        ProviderAuthRefreshResult,
        Object(
            &[required(
                "health",
                &Named(&ProviderAuthChangedPayload::MODEL)
            )],
            false
        )
    );
    wire_type!(
        ProviderAuthStatusParams,
        Object(&[optional("profile", &Union(&[Text, Null]))], false)
    );
    wire_type!(
        ProviderAuthStatusResult,
        Object(
            &[required(
                "providers",
                &List(&Named(&ProviderAuthChangedPayload::MODEL), usize::MAX)
            )],
            false
        )
    );
}
