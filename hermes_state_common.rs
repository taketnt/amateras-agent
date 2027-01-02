//! The title-provenance constants code outside the session store imports. They are the values
//! stored in `sessions.title_source`, so they cannot change without a data migration.

pub const TITLE_SOURCE_DERIVED: &str = "derived";
pub const TITLE_SOURCE_LLM: &str = "llm";

#[cfg(test)]
mod tests {
    use crate::persistence::sqlite::_state::common as store;

    #[test]
    fn values_match_the_store() {
        assert_eq!(super::TITLE_SOURCE_DERIVED, store::TITLE_SOURCE_DERIVED);
        assert_eq!(super::TITLE_SOURCE_LLM, store::TITLE_SOURCE_LLM);
    }
}
