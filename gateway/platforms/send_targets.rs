//! Public declarations for standalone platform senders. No transport is opened.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StandaloneSendPolicy {
    pub label: &'static str,
    pub media: bool,
    pub all_sends: bool,
    pub sends_while_disabled: bool,
    pub captionable: bool,
    pub empty_list_between_chunks: bool,
    pub forward_force_document: bool,
    pub mentions: bool,
    pub text_direct: bool,
    pub reply_file_over: usize,
    pub media_via_adapter: bool,
}

pub fn parse_nonempty(reference: &str) -> Option<(&str, Option<&str>)> {
    let id = reference.trim();
    (!id.is_empty()).then_some((id, None))
}
