use super::skills_hub_models::Files;
use sha2::{Digest, Sha256};
/// Upstream interchange identifier for normalized files, never an authorization proof.
pub fn content_hash(files: &Files) -> String {
    let mut h = Sha256::new();
    for (path, data) in files {
        h.update(path.as_bytes());
        h.update([0]);
        h.update(data)
    }
    format!("sha256:{}", &format!("{:x}", h.finalize())[..16])
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    pub file: String,
    pub reason: String,
}
pub fn inspect(files: &Files) -> Result<Vec<Finding>, &'static str> {
    let mut findings = Vec::new();
    for (file, bytes) in files {
        if file.starts_with("assets/") && std::str::from_utf8(bytes).is_err() {
            continue;
        }
        let text = std::str::from_utf8(bytes).map_err(|_| "invalid skill text")?;
        for reason in crate::approval::threat_patterns::scan_for_threats(text, "strict")? {
            findings.push(Finding {
                file: file.clone(),
                reason,
            });
        }
    }
    Ok(findings)
}
