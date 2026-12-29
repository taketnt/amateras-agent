//! Tool-facing approval API. Require explicit scope and policy for every invocation.
pub use crate::approval::context::{ApprovalContext, ScopedGate, ScopedGate as Gate};
pub use crate::approval::gate::Choice;
