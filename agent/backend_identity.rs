//! Compare failures at the appropriate scope without copying credentials.
#[derive(Clone, PartialEq, Eq)]
pub struct BackendIdentity {
    pub provider: String,
    pub model: String,
    pub base_url: String,
}
#[derive(Clone, Copy)]
pub enum FailureScope {
    Credential,
    Endpoint,
    Model,
}
impl BackendIdentity {
    pub fn new(provider: &str, model: &str, url: &str) -> Self {
        Self {
            provider: provider.trim().to_ascii_lowercase(),
            model: model.trim().to_ascii_lowercase(),
            base_url: url.trim().trim_end_matches('/').to_ascii_lowercase(),
        }
    }
    pub fn same(
        &self,
        other: &Self,
        scope: FailureScope,
        registered: impl Fn(&str) -> bool,
    ) -> bool {
        let labels = !self.provider.is_empty() && !other.provider.is_empty();
        let urls = !self.base_url.is_empty() && !other.base_url.is_empty();
        let same_provider = labels && self.provider == other.provider;
        let same_url = urls && self.base_url == other.base_url;
        match scope {
            FailureScope::Credential => {
                if labels {
                    same_provider
                } else {
                    same_url
                }
            }
            FailureScope::Endpoint => {
                if urls {
                    same_url
                } else {
                    same_provider
                }
            }
            FailureScope::Model => {
                !self.model.is_empty()
                    && self.model == other.model
                    && if same_provider {
                        !urls || same_url
                    } else {
                        same_url
                            && !(labels
                                && registered(&self.provider)
                                && registered(&other.provider))
                    }
            }
        }
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    BackendIdentity {
        provider => "",
        model => "",
        base_url => "",
    }
}

crate::native::records::labels! {
    FailureScope {
        Model => "model",
        Credential => "credential",
        Endpoint => "endpoint",
    }
}
