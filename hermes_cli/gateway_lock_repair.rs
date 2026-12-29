//! Request-scoped gateway.lock policy. Pass the same decision through overlay resolution.
use std::path::Path;

#[derive(Clone, Copy, Debug, Default)]
pub struct Operation {
    pub has_foreign_unit_home: bool,
    pub has_foreign_legacy_home: bool,
}

pub fn may_repair_lock(
    home: &Path,
    operation: Option<Operation>,
    confirmed_local: impl FnOnce(&Path) -> bool,
) -> bool {
    match operation {
        None => true,
        Some(op) => {
            !op.has_foreign_unit_home && !op.has_foreign_legacy_home && confirmed_local(home)
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Decision(Option<bool>);

impl Decision {
    pub fn decided(self, repair: Option<bool>, evaluate: impl FnOnce() -> bool) -> bool {
        repair.or(self.0).unwrap_or_else(evaluate)
    }

    pub fn holding<T>(repair: bool, visit: impl FnOnce(Self) -> T) -> T {
        visit(Self(Some(repair)))
    }

    pub fn lock_decision<T>(
        self,
        evaluate: impl FnOnce() -> bool,
        visit: impl FnOnce(Self) -> T,
    ) -> T {
        Self::holding(self.decided(None, evaluate), visit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_cannot_change_outer_home_decision() {
        let request = Decision::default();
        request.lock_decision(
            || false,
            |outer| {
                outer.lock_decision(
                    || panic!("overlay re-evaluated"),
                    |inner| {
                        assert!(!inner.decided(None, || true));
                        assert!(inner.decided(Some(true), || false));
                    },
                );
            },
        );
        assert!(request.decided(None, || true));
    }

    #[test]
    fn adopted_homes_are_checked_before_the_target() {
        let op = Operation {
            has_foreign_legacy_home: true,
            ..Operation::default()
        };
        assert!(!may_repair_lock(
            Path::new("profile"),
            Some(op),
            |_| panic!()
        ));
        assert!(!may_repair_lock(
            Path::new("profile"),
            Some(Operation::default()),
            |_| false
        ));
    }
}
