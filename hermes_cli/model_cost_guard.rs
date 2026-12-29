//! Static selection warnings only. No billing lookup, cost calculation or network access.
use super::model_switch_providers::approved_provider;

pub const GPT55_PRO_OPENROUTER_ID: &str = "openai/gpt-5.5-pro";
pub const GPT55_SUGGESTION: &str = "Did you mean to select openai/gpt-5.5?";

#[derive(Clone, Copy)]
pub struct CatalogNotice<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub above_warning_threshold: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExpensiveModelWarning {
    pub provider: &'static str,
    pub message: &'static str,
    pub suggestion: Option<&'static str>,
}

pub fn expensive_model_warning(
    model: &str,
    provider: &str,
    notice: Option<CatalogNotice<'_>>,
) -> Option<ExpensiveModelWarning> {
    let provider = approved_provider(provider)?;
    let model = model.trim();
    if model.is_empty() {
        return None;
    }
    let confusion = provider == "openrouter" && model.eq_ignore_ascii_case(GPT55_PRO_OPENROUTER_ID);
    let flagged = notice.is_some_and(|row| {
        row.above_warning_threshold
            && approved_provider(row.provider) == Some(provider)
            && row.model.trim() == model
    });
    (confusion || flagged).then_some(ExpensiveModelWarning {
        provider,
        message: "Review this high-cost model selection before continuing.",
        suggestion: confusion.then_some(GPT55_SUGGESTION),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warnings_require_a_matching_route() {
        let notice = CatalogNotice {
            provider: "anthropic",
            model: "a",
            above_warning_threshold: true,
        };
        assert!(expensive_model_warning("a", "custom", Some(notice)).is_none());
        assert!(expensive_model_warning("b", "anthropic", Some(notice)).is_none());
        assert!(expensive_model_warning("a", "anthropic", Some(notice)).is_some());
        assert_eq!(
            expensive_model_warning(GPT55_PRO_OPENROUTER_ID, "openrouter", None)
                .unwrap()
                .suggestion,
            Some(GPT55_SUGGESTION)
        );
    }
}
