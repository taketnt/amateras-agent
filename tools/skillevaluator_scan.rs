//! Interpret externally supplied advisory reports without launching an evaluator.
use serde_json::Value;
#[derive(Default)]
pub struct Report {
    pub incomplete: Vec<String>,
    pub failed: bool,
    pub findings: Vec<(String, String, String)>,
}
impl Report {
    pub fn passed(&self) -> bool {
        !self.failed && self.findings.is_empty() && self.incomplete.is_empty()
    }
}
pub fn parse_report(doc: &Value) -> Option<Report> {
    let mut result = Report::default();
    let rows = doc["results"].as_array()?;
    if rows.is_empty() {
        return None;
    }
    for row in rows {
        let validator = row["validator"].as_str()?;
        if row["status"]
            .as_str()
            .is_some_and(|s| s.eq_ignore_ascii_case("incomplete"))
        {
            result.incomplete.push(validator.into())
        } else if row["passed"] != true {
            result.failed = true
        }
        if let Some(raw) = row.get("findings") {
            for item in raw.as_array()? {
                result.findings.push((
                    validator.into(),
                    item["check_name"].as_str()?.into(),
                    item["severity"]
                        .as_str()
                        .unwrap_or("info")
                        .to_ascii_lowercase(),
                ));
            }
        }
    }
    Some(result)
}

crate::hermes_cli::config::readers! {
    SkillsCfg {
        tier1_advisory => true,
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    pub struct Tier1Finding {
        check: String,
        validator: String,
        severity: String,
        message: String,
        file: String => "",
        line: i64 => 0,
        suggestion: String => "",
    }
}

pub fn matches_secrets_class_checks(value: &str) -> bool {
    matches!(
        value,
        "database_credentials"
            | "hardcoded_secrets"
            | "jwt_tokens"
            | "webhook_urls"
            | "aws_identifiers"
            | "github_tokens"
            | "private_keys"
    )
}

crate::native::inputs::fields! {
    @module result_inputs;
    Res {
        findings => [],
        passed => true,
        status => "",
        validator => "unknown",
    }
}

pub const SCAN_TIMEOUT_SECONDS: usize = 120;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Report {
        results => [],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    SkillsCfg {
        tier1_advisory => true,
    }
}

crate::native::inputs::normalized! {
    Res {
        status_lower ["status"] lower true false => "",
    }
}
