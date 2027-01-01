//! Keep the previous backend down when a local migration may still own this home.
use crate::amateras_constants::get_amateras_home;
use serde_json::Value;
use std::{fs, io, path::Path};

pub const MANIFEST_NAME: &str = "backend_migration.json";

pub fn backend_retired_by_migration(home: Option<&Path>) -> bool {
    let path = match home {
        Some(root) => root.join(MANIFEST_NAME),
        None => match get_amateras_home() {
            Ok(root) => root.join(MANIFEST_NAME),
            Err(_) => return false,
        },
    };
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
        Err(_) => return path.exists(),
    };
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    let Ok(doc) = serde_json::from_str::<Value>(text) else {
        return path.exists();
    };
    !matches!(doc["state"].as_str(), Some("restored" | "rolled_back"))
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Manifest {
        state,
    }
}

crate::native::inputs::required! {
    Manifest {
        state,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_recovery_reopens_the_old_backend() -> io::Result<()> {
        let dir =
            std::env::temp_dir().join(format!("amateras-backend-marker-{}", std::process::id()));
        fs::create_dir(&dir)?;
        let marker = dir.join(MANIFEST_NAME);
        assert!(!backend_retired_by_migration(Some(&dir)));
        for state in [
            "restored",
            "rolled_back",
            "failed",
            "running",
            "done",
            "unknown",
        ] {
            fs::write(&marker, format!("\u{feff}{{\"state\":\"{state}\"}}"))?;
            assert_eq!(
                backend_retired_by_migration(Some(&dir)),
                !matches!(state, "restored" | "rolled_back")
            );
        }
        for broken in ["", "null", "[]", "{}", "{\"state\":1}"] {
            fs::write(&marker, broken)?;
            assert!(backend_retired_by_migration(Some(&dir)));
        }
        fs::remove_dir_all(dir)
    }
}
