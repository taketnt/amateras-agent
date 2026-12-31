#[derive(Default)]
pub struct Output<'a> {
    pub platform: &'a str,
    pub quiet: bool,
    pub suppress: bool,
    pub tty: bool,
    pub printer: bool,
    pub tool_callback: bool,
}
impl Output<'_> {
    pub fn visible(&self) -> bool {
        !self.suppress && !super::thread_scoped_output::silenced()
    }
    pub fn should_start_quiet_spinner(&self) -> bool {
        self.visible() && (self.printer || self.tty)
    }
    pub fn should_emit_quiet_tool_messages(&self) -> bool {
        self.visible() && self.quiet && !self.tool_callback && self.platform == "cli"
    }
    pub fn status(&self, text: &str) -> Option<String> {
        (self.visible() && !self.quiet && (self.printer || self.tty))
            .then(|| crate::utils::text::sanitize_display_text(text))
    }
}
