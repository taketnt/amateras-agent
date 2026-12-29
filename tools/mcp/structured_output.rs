//! Only output contract mismatches may degrade to unvalidated content.
use serde_json::Value;
use std::collections::BTreeSet;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationProblem {
    InvalidSchema,
    InvalidContent,
    MissingContent,
    Other,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Validation {
    Checked,
    Unvalidated {
        problem: ValidationProblem,
        first_warning: bool,
    },
}
#[derive(Default)]
pub struct LenientOutputValidation {
    warned: BTreeSet<(String, String)>,
}
impl LenientOutputValidation {
    pub fn validate(
        &mut self,
        server: &str,
        tool: &str,
        schema: Option<&Value>,
        result: &Value,
        validator: impl FnOnce(&Value) -> Result<(), ValidationProblem>,
    ) -> Result<Validation, ValidationProblem> {
        if schema.is_none_or(Value::is_null) {
            return validator(result).map(|_| Validation::Checked);
        }
        let problem = if result
            .get("structuredContent")
            .or_else(|| result.get("structured_content"))
            .is_none()
        {
            ValidationProblem::MissingContent
        } else {
            match validator(result) {
                Ok(()) => return Ok(Validation::Checked),
                Err(ValidationProblem::Other) => return Err(ValidationProblem::Other),
                Err(reason) => reason,
            }
        };
        let first_warning = self.warned.insert((server.to_owned(), tool.to_owned()));
        Ok(Validation::Unvalidated {
            problem,
            first_warning,
        })
    }
}
