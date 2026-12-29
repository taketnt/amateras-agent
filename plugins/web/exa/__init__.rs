//! Explicit Exa plugin registration. Construction performs no I/O.
use super::provider::ExaWebSearchProvider;

pub fn register() -> ExaWebSearchProvider {
    ExaWebSearchProvider
}
