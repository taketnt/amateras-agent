use super::{
    base::Request,
    canonical::Cancel,
    canonical_hello::ClientHello,
    canonical_sessions::{Create, Submit},
    canonical_stored_reads::Transcript,
};
impl Request for Create<'_> {
    const METHOD: &'static str = "session.create";
}
impl Request for Submit<'_> {
    const METHOD: &'static str = "prompt.submit";
}
impl Request for Cancel<'_> {
    const METHOD: &'static str = "prompt.cancel";
}
impl Request for ClientHello {
    const METHOD: &'static str = "client.hello";
}
impl Request for Transcript<'_> {
    const METHOD: &'static str = "session.transcript";
}
impl Request for super::canonical_sessions::Approval<'_> {
    const METHOD: &'static str = "approval.respond";
}
impl Request for super::liveness::ClientCapabilities {
    const METHOD: &'static str = "client.capabilities";
}
