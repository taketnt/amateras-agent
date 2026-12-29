//! A scoped display hint, never a grant. Propagate explicitly across threads.
use std::cell::Cell;
pub const CARD: &str = "card";
pub const SIDE: &str = "side";
pub const LINK: &str = "link";
pub const SIDE_AGENT_TOOL_DROPS: &[&str] = &["manage_connections"];
thread_local! {static SURFACE:Cell<&'static str>=const{Cell::new(LINK)};}
pub fn connection_surface() -> &'static str {
    SURFACE.with(Cell::get)
}
pub fn agent_connection_surface(has_callback: bool, side_agent: bool) -> &'static str {
    if has_callback {
        CARD
    } else if side_agent {
        SIDE
    } else {
        LINK
    }
}
pub fn side_agent_tool_drops(side_agent: bool) -> &'static [&'static str] {
    if side_agent {
        SIDE_AGENT_TOOL_DROPS
    } else {
        &[]
    }
}
pub fn scoped_connection_surface<T>(surface: &str, run: impl FnOnce() -> T) -> T {
    struct Reset(&'static str);
    impl Drop for Reset {
        fn drop(&mut self) {
            SURFACE.with(|s| s.set(self.0))
        }
    }
    let value = match surface {
        CARD => CARD,
        LINK => LINK,
        _ => SIDE,
    };
    let _restore = Reset(SURFACE.with(|s| s.replace(value)));
    run()
}
#[test]
fn nested_surface() {
    scoped_connection_surface(CARD, || {
        assert_eq!(scoped_connection_surface(SIDE, connection_surface), SIDE);
        assert_eq!(connection_surface(), CARD);
    });
    assert_eq!(connection_surface(), LINK);
    assert_eq!(agent_connection_surface(true, true), CARD);
}
