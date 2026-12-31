/// The host supplies approved endpoints without embedded authentication.
pub fn report_target<'a>(url: &'a str, approved: &[&str]) -> Option<&'a str> {
    let addr = url.strip_prefix("https://")?;
    let host = addr.split('/').next()?;
    if !approved.contains(&url)
        || host.is_empty()
        || host.split('.').any(|label| {
            label.is_empty()
                || label.starts_with('-')
                || label.ends_with('-')
                || !label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        || url.contains(['@', '?', '#', '\\'])
        || !url.bytes().all(|b| b.is_ascii_graphic())
    {
        return None;
    }
    Some(url)
}

crate::native::records::record! {
    pub struct ReportTarget {
        url: String,
        credential: String,
    }
}
