//! Local diagnostics for failed writes. Never send the failing path to a remote service.
use crate::storage_errors::is_disk_full_error;
use crate::storage_space::no_space_at;
use serde_json::Value;
use std::path::Path;

pub fn says_disk_full(home: &Path, code: Option<i32>, message: &str, data: &Value) -> bool {
    data["cause"] == "disk_full"
        || is_disk_full_error(code, message)
        || (data["reason"] == "storage_unavailable" && no_space_at(home))
}

pub fn out_of_space(home: &Path, code: Option<i32>, message: &str, data: &Value) -> bool {
    says_disk_full(home, code, message, data) || no_space_at(home)
}

pub fn disk_full_notice(consequence: &str, path: &Path) -> String {
    format!(
        "The disk holding {} is full. {consequence} Free some disk space before retrying.",
        path.display()
    )
}

pub fn reserve_release_notice(root: &Path) -> String {
    if no_space_at(root) {
        disk_full_notice(
            "Amateras released its emergency reserve but a filesystem snapshot may still hold the space.",
            root,
        )
    } else {
        format!(
            "Amateras released its emergency reserve on {}. Free space soon.",
            root.display()
        )
    }
}

pub fn unsaved_reply_notice(cause: &str, home: &Path) -> String {
    let action = if cause == "disk" {
        format!(
            "Check free space and permissions on {}.",
            home.join("state.db").display()
        )
    } else {
        format!("History write failed ({cause}). Run `amateras doctor`.")
    };
    format!("This reply was not saved and will be missing on resume. {action}")
}

pub fn unsaved_exit_notice(cause: &str) -> String {
    let why = if cause == "disk" {
        "the disk was full"
    } else {
        cause
    };
    format!("A reply was not saved ({why}). Resuming will omit that reply.")
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct StorageFailure {
        cause: String,
        code: String,
        gloss: String,
        action: String,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        cause,
        reason,
    }
}

crate::native::inputs::checks! {
    Data {
        cause_is_disk_full ["cause"] eq => "disk_full",
        reason_is_storage_unavailable ["reason"] eq => "storage_unavailable",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unrelated_connection_errors_do_not_imply_a_failed_write() {
        let home = Path::new(".");
        assert!(!says_disk_full(home, None, "disconnected", &Value::Null));
        assert!(says_disk_full(
            home,
            None,
            "",
            &json!({"cause":"disk_full"})
        ));
        assert!(says_disk_full(home, Some(13), "", &Value::Null));
    }
}
