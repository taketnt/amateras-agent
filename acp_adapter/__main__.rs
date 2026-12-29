//! Explicit ACP entry point for the Amateras host.
use super::entry::{parse_args, Action};
pub fn main(
    args: &[String],
    host: impl FnOnce(Action) -> Result<i32, String>,
) -> Result<i32, String> {
    host(parse_args(args)?)
}
