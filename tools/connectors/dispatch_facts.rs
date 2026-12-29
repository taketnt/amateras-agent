use super::data_use::{DataUse, Requirements, SessionDataUse};
#[derive(Clone, Default, Debug, PartialEq, Eq)]
pub struct DispatchFacts {
    pub data_use: Requirements,
    pub untrusted_source: Option<String>,
    pub effect_disposition: Option<&'static str>,
}
pub struct Collector<'a> {
    pub data: DataUse<'a>,
    untrusted: Option<String>,
    unknown: bool,
}
pub fn collect_dispatch_facts(session: &mut SessionDataUse) -> Collector<'_> {
    Collector {
        data: session.collect_data_use(),
        untrusted: None,
        unknown: false,
    }
}
impl Collector<'_> {
    pub fn record_untrusted(&mut self, name: &str) {
        self.untrusted.get_or_insert_with(|| name.into());
    }
    pub fn record_effect_unknown(&mut self, _name: &str) {
        self.unknown = true;
    }
    pub fn snapshot(&self) -> DispatchFacts {
        DispatchFacts {
            data_use: self.data.snapshot(),
            untrusted_source: self.untrusted.clone(),
            effect_disposition: self.unknown.then_some("unknown"),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_requests_share_only_floor() {
        let mut session = SessionDataUse::default();
        let mut c = collect_dispatch_facts(&mut session);
        c.record_untrusted("first");
        c.record_untrusted("second");
        c.data.record_data_use(["private".into()]);
        assert_eq!(c.snapshot().untrusted_source.as_deref(), Some("first"));
        assert_eq!(
            collect_dispatch_facts(&mut session).snapshot(),
            DispatchFacts::default()
        );
        assert!(session.session_data_use().contains("private"));
    }
}
