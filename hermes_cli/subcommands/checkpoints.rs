//! Checkpoint maintenance uses the same argument specification for help and execution.
pub(super) use super::super::checkpoints::commands;
use super::_shared::ParseResult;

pub fn parse(words: &[&str]) -> ParseResult {
    super::super::checkpoints::parse(words)
}

#[test]
fn registry_routes_checkpoint_actions() {
    use super::{_registry, _shared::Parsed};
    let Parsed::Args(args) = _registry::parse(&["checkpoints", "status", "--limit", "3"]).unwrap()
    else {
        panic!("expected arguments");
    };
    assert_eq!(args["limit"], 3);
    assert!(_registry::parse(&["checkpoints", "prune", "--retention-days", "-2"]).is_err());
}
