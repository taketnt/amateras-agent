//! Creation labels are provenance, independent of the current routing surface.
pub const SURFACES: [(&str, &str); 6] = [
    ("cli", "cli"),
    ("tui", "tui"),
    ("gui", "desktop"),
    ("acp", "acp"),
    ("tool", "cli"),
    ("oneshot", "cli"),
];
pub const STORED_AS_LOCAL: [&str; 4] = ["cli", "tui", "gui", "acp"];

pub fn created_surface(label: Option<&str>) -> Option<&str> {
    match label? {
        "" | "local" | "unknown" => None,
        "gui" => Some("desktop"),
        other => Some(other),
    }
}
