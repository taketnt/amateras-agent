//! Preserve unknown flags on legacy attachments.
pub fn pad_inline_flags(media_urls: &[String], flags: &[Option<bool>]) -> Vec<Option<bool>> {
    let mut padded = flags.to_vec();
    padded.resize(flags.len().max(media_urls.len()), None);
    padded
}
