use std::io::IsTerminal;

pub fn color_enabled(tty: bool, no_color: bool, term: Option<&str>) -> bool {
    tty && !no_color && term != Some("dumb")
}

pub fn should_use_color() -> bool {
    color_enabled(
        std::io::stdout().is_terminal(),
        std::env::var_os("NO_COLOR").is_some(),
        std::env::var("TERM").ok().as_deref(),
    )
}

pub struct Colors;

impl Colors {
    pub const RESET: &'static str = "\x1b[0m";
    pub const BOLD: &'static str = "\x1b[1m";
    pub const DIM: &'static str = "\x1b[2m";
    pub const RED: &'static str = "\x1b[31m";
    pub const GREEN: &'static str = "\x1b[32m";
    pub const YELLOW: &'static str = "\x1b[33m";
    pub const BLUE: &'static str = "\x1b[34m";
    pub const MAGENTA: &'static str = "\x1b[35m";
    pub const CYAN: &'static str = "\x1b[36m";
}

pub fn color(text: &str, codes: &[&str]) -> String {
    if should_use_color() {
        format!("{}{text}{}", codes.concat(), Colors::RESET)
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirection_and_overrides_disable_color() {
        assert!(!color_enabled(false, false, None));
        assert!(!color_enabled(true, true, None));
        assert!(!color_enabled(true, false, Some("dumb")));
        assert!(color_enabled(true, false, Some("xterm")));
    }
}
