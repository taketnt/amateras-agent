//! Read-only pause checks at admission boundaries. Never remove a sentinel.
use std::{
    fs,
    path::{Path, PathBuf},
};
pub const SENTINEL_NAME: &str = "ESTOP";
pub fn sentinel_path(home: &Path) -> PathBuf {
    home.join(SENTINEL_NAME)
}
pub fn is_engaged(home: &Path, root: Option<&Path>) -> bool {
    std::iter::once(home).chain(root.filter(|r|*r!=home)).any(|dir|{
!matches!(fs::symlink_metadata(sentinel_path(dir)),Err(e) if e.kind()==std::io::ErrorKind::NotFound)
})
}
#[derive(Clone)]
pub struct Boundary {
    home: PathBuf,
    root: Option<PathBuf>,
}
impl Boundary {
    pub fn new(home: PathBuf, root: Option<PathBuf>) -> Self {
        Self { home, root }
    }
    pub fn check(&self) -> Result<(), String> {
        if is_engaged(&self.home, self.root.as_deref()) {
            Err("Amateras is paused (ESTOP)".into())
        } else {
            Ok(())
        }
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    State {
        reason,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Raw {
        engaged_at || null,
        reason || null,
    }
}

crate::native::inputs::required! {
    State {
        reason,
    }
}
