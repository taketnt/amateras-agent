//! Buffered doctor output. The CLI owns printing and error redaction.
use super::colors::{color, Colors};
use std::{fs, io, path::Path};

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Finding {
    pub issues: Vec<String>,
    pub manual_issues: Vec<String>,
    pub fixed: usize,
}

impl Finding {
    pub fn merge(&mut self, other: Self) {
        self.issues.extend(other.issues);
        self.manual_issues.extend(other.manual_issues);
        self.fixed += other.fixed;
    }
}

#[derive(Default)]
pub struct Report {
    pub lines: Vec<String>,
}

impl Report {
    fn mark(&mut self, glyph: &str, code: &str, text: &str, detail: &str) {
        let mut line = format!("  {} {text}", color(glyph, &[code]));
        if !detail.is_empty() {
            line.push(' ');
            line.push_str(&color(detail, &[Colors::DIM]));
        }
        self.lines.push(line);
    }

    pub fn check_ok(&mut self, text: &str, detail: &str) {
        self.mark("✓", Colors::GREEN, text, detail);
    }

    pub fn check_fail(&mut self, text: &str, detail: &str) {
        self.mark("✗", Colors::RED, text, detail);
    }

    pub fn check_warn(&mut self, text: &str, detail: &str) {
        self.mark("⚠", Colors::YELLOW, text, detail);
    }

    pub fn check_info(&mut self, text: &str) {
        self.lines
            .push(format!("    {} {text}", color("→", &[Colors::CYAN])));
    }

    pub fn check_bool(
        &mut self,
        cond: bool,
        ok: (&str, &str),
        bad: (&str, &str),
        fail: bool,
    ) -> bool {
        if cond {
            self.check_ok(ok.0, ok.1);
        } else if fail {
            self.check_fail(bad.0, bad.1);
        } else {
            self.check_warn(bad.0, bad.1);
        }
        cond
    }

    pub fn section(&mut self, title: &str) {
        self.lines.push(String::new());
        self.lines
            .push(color(&format!("◆ {title}"), &[Colors::CYAN, Colors::BOLD]));
    }

    pub fn fail_and_issue(
        &mut self,
        text: &str,
        detail: &str,
        fix: &str,
        issues: &mut Vec<String>,
    ) {
        self.check_fail(text, detail);
        issues.push(fix.to_owned());
    }

    pub fn ensure_dir(
        &mut self,
        f: &mut Finding,
        should_fix: bool,
        path: &Path,
        exists: &str,
        created: &str,
        missing: &str,
    ) -> io::Result<()> {
        if path.try_exists()? {
            self.check_ok(exists, "");
        } else if should_fix {
            fs::create_dir_all(path)?;
            self.check_ok(created, "");
            f.fixed += 1;
        } else {
            self.check_warn(missing, "(will be created on first use)");
        }
        Ok(())
    }

    pub fn doctor_check(
        &mut self,
        should_fix: bool,
        on_error: Option<(&str, &str)>,
        check: impl FnOnce(&mut Self, bool, &mut Finding) -> Result<(), String>,
    ) -> Result<Finding, String> {
        let mut finding = Finding::default();
        if let Err(err) = check(self, should_fix, &mut finding) {
            let Some((text, detail)) = on_error else {
                return Err(err);
            };
            warn_on_error(text, detail, &err, |t, d| self.check_warn(t, d));
        }
        Ok(finding)
    }
}

pub fn warn_on_error(text: &str, detail: &str, err: &str, report: impl FnOnce(&str, &str)) {
    if !text.is_empty() {
        report(&text.replace("{e}", err), &detail.replace("{e}", err));
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    Finding {
        issues => [],
        manual_issues => [],
        fixed => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn best_effort_preserves_partial_findings() {
        let mut r = Report::default();
        let f = r
            .doctor_check(false, Some(("check", "({e})")), |r, _, f| {
                r.fail_and_issue("offline", "", "retry", &mut f.issues);
                Err("busy".into())
            })
            .unwrap();
        assert_eq!(f.issues, ["retry"]);
        assert!(r.lines[1].contains("(busy)"));
        assert!(r
            .doctor_check(false, None, |_, _, _| Err("x".into()))
            .is_err());
        assert_eq!(r.lines.len(), 2);
    }
}
