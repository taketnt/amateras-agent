//! Distinct backend-issued counters. Callers compare values for equality only.
//! No arithmetic or implicit conversions are defined between fence domains.
macro_rules! fence {
    ($name:ident) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub struct $name(u64);
        impl $name {
            pub const fn new(value: u64) -> Self {
                Self(value)
            }
            pub const fn value(self) -> u64 {
                self.0
            }
        }
    };
}
fence!(AuthorityEpoch);
fence!(SessionRevision);
fence!(ExecutionGeneration);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fence_domains_preserve_exact_values() {
        assert_eq!(AuthorityEpoch::new(0).value(), 0);
        assert_eq!(SessionRevision::new(u64::MAX).value(), u64::MAX);
        let g = ExecutionGeneration::new(9007199254740993);
        assert_eq!(ExecutionGeneration::new(g.value()), g);
        assert_ne!(g, ExecutionGeneration::new(9007199254740992));
    }
}
