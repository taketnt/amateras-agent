//! Read-only session ownership diagnostics. The host supplies local cutover facts.
use super::doctor_report::{Finding, Report};

#[derive(Clone, Copy)]
pub enum Verdict {
    Cloud,
    Clean,
    Legacy,
    Standalone,
}

pub struct Facts {
    pub verdict: Verdict,
    pub headline: String,
    pub next_step: Option<String>,
}

pub fn check_web_surface(
    report: &mut Report,
    collect: impl FnOnce() -> Result<Facts, String>,
) -> Finding {
    report
        .doctor_check(
            false,
            Some(("Web surface", "(could not check: {e})")),
            |r, _, _| {
                let facts = collect()?;
                match facts.verdict {
                    Verdict::Cloud | Verdict::Clean => {
                        r.check_ok(&facts.headline, "");
                        return Ok(());
                    }
                    Verdict::Legacy => {
                        r.check_warn(&facts.headline, "");
                        r.check_info("Mobile and Desktop do not share one session owner with the gateway in this mode.");
                    }
                    Verdict::Standalone => {
                        r.check_ok(&facts.headline, "");
                        r.check_info("The old service stays in place; its chat sessions run in the gateway.");
                    }
                }
                r.check_info(facts.next_step.as_deref().unwrap_or_default());
                Ok(())
            },
        )
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_verdict_never_changes_exit_status() {
        for (verdict, count) in [
            (Verdict::Cloud, 1),
            (Verdict::Clean, 1),
            (Verdict::Legacy, 3),
            (Verdict::Standalone, 3),
        ] {
            let mut report = Report::default();
            let f = check_web_surface(&mut report, || {
                Ok(Facts {
                    verdict,
                    headline: "home".into(),
                    next_step: None,
                })
            });
            assert_eq!(f, Finding::default());
            assert_eq!(report.lines.len(), count);
        }
        let mut report = Report::default();
        assert_eq!(
            check_web_surface(&mut report, || Err("busy".into())),
            Finding::default()
        );
        assert!(report.lines[0].contains("could not check: busy"));
    }
}
