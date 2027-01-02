pub const PLATFORM_HINT: &str = concat!(
    "You are in a Slack workspace communicating with your user. Standard markdown is auto-converted to Slack ",
    "formatting (bold, headers, links, code); tables are NOT supported — use bullet lists or labeled lines. You ",
    "can send media files natively: include MEDIA:/absolute/path/to/file in your response. Images (.png, .jpg, ",
    ".webp) are uploaded as photo attachments, audio as file attachments. You can also include image URLs in ",
    "markdown format ![alt](url) and they will be uploaded as attachments.",
);

#[cfg(test)]
mod tests {
    #[test]
    fn hint_keeps_the_cached_prompt_bytes() {
        assert!(super::PLATFORM_HINT
            .starts_with("You are in a Slack workspace communicating with your user. "));
        assert!(super::PLATFORM_HINT.ends_with("and they will be uploaded as attachments."));
        assert_eq!(super::PLATFORM_HINT.chars().count(), 490);
    }
}
