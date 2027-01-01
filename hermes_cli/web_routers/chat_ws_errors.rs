pub fn chat_start_failure_message(reason: &str, full: bool) -> &'static str {
    if full {
        "Too many terminals. Close one before starting another."
    } else if ["'node'", "'npm'", "Node.js"]
        .iter()
        .any(|key| reason.contains(key))
    {
        "Chat needs Node.js and npm."
    } else {
        "The terminal process could not be launched."
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Text {
        node_js ["Node.js"],
    }
}
