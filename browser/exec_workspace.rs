//! No environment values are exposed by a workspace listing.
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
};
pub const LISTING_MAX_BYTES: u64 = 256 * 1024;
pub const LOADED_FILES: [&str; 2] = ["agent_helpers.py", ".env"];
pub type Pins = BTreeMap<String, Option<String>>;
#[derive(PartialEq, Eq)]
pub struct WorkspaceSnapshot {
    root: PathBuf,
    pins: Pins,
    env_listing: String,
}
pub(super) fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}
fn env_listing(text: &str) -> io::Result<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if line.contains("-----BEGIN ") || line.contains("-----END ") || line.ends_with('\\') {
            return Err(io::Error::other("multi-line environment not supported"));
        }
        if line.starts_with('#') || line.is_empty() {
            continue;
        }
        let (name, value) = line
            .split_once('=')
            .ok_or_else(|| io::Error::other("invalid assignment"))?;
        let name = name.trim();
        let value = value.trim();
        if name.is_empty()
            || name.as_bytes()[0].is_ascii_digit()
            || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || (value.contains(['\'', '"'])
                && !(value.len() >= 2
                    && value.starts_with(['\'', '"'])
                    && value.as_bytes().first() == value.as_bytes().last()
                    && !value[1..value.len() - 1].contains(['\'', '"', '\\'])))
        {
            return Err(io::Error::other("ambiguous environment assignment"));
        }
        let prefix = if seen.insert(name) {
            ""
        } else {
            "# duplicate, ignored: "
        };
        out.push(format!("{prefix}{name}=***"));
    }
    Ok(out.join("\n"))
}
fn read_file(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
        Ok(m) if !m.is_file() || m.len() > LISTING_MAX_BYTES => {
            return Err(io::Error::other("unsafe workspace entry"))
        }
        _ => {}
    }
    let file = fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::other("invalid workspace file"));
    }
    let mut data = Vec::new();
    file.take(LISTING_MAX_BYTES + 1).read_to_end(&mut data)?;
    if data.len() as u64 > LISTING_MAX_BYTES {
        return Err(io::Error::other("workspace file too large"));
    }
    Ok(Some(data))
}
impl WorkspaceSnapshot {
    /// Only call for a trusted, local workspace selected by the host.
    pub fn read(root: &Path) -> io::Result<Self> {
        if !root.is_absolute() || !root.is_dir() {
            return Err(io::Error::other("missing browser workspace"));
        }
        let root = root.canonicalize()?;
        let mut pins = Pins::new();
        let mut listing = String::new();
        for name in LOADED_FILES {
            let data = read_file(&root.join(name))?;
            if let Some(raw) = data.as_deref() {
                let text = std::str::from_utf8(raw)
                    .map_err(|_| io::Error::other("invalid workspace encoding"))?;
                if name == ".env" {
                    listing = env_listing(text)?;
                }
            }
            pins.insert(name.into(), data.as_deref().map(digest));
        }
        Ok(Self {
            root,
            pins,
            env_listing: listing,
        })
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn listing(&self) -> &str {
        &self.env_listing
    }
    pub fn digests(&self) -> &Pins {
        &self.pins
    }
    pub fn unchanged_in(&self, path: &Path) -> bool {
        Self::read(path).is_ok_and(|s| s == *self)
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct LoadedFile {
        path: std::path::PathBuf,
        role: String,
        raw: Option<Vec<u8>>,
    }
}

crate::native::failure::named! {
    UnshowableWorkspaceFile: ["Exception"],
}
