//! Local provider discovery. Neither provider code nor secret bytes cross this interface.
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretStoreRefused {
    InvalidName,
    UnsafePath,
    Disabled,
    Removed,
    Isolation,
    Unavailable,
    NameMismatch,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Bundled,
    User,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProviderDir {
    pub name: String,
    pub path: PathBuf,
    pub origin: Origin,
}
/// Trusted metadata for a local, pre-registered provider. No dynamic imports.
pub trait Catalog {
    fn bundled_root(&self) -> &Path;
    fn user_root(&self) -> Option<&Path>;
    fn registered(&self, directory: &ProviderDir) -> Result<bool, SecretStoreRefused>;
    fn disabled(&self, directory: &ProviderDir) -> Result<bool, SecretStoreRefused>;
    fn removed_from_catalog(&self, directory: &ProviderDir) -> Result<bool, SecretStoreRefused>;
    fn in_process_allowed(&self, directory: &ProviderDir) -> Result<bool, SecretStoreRefused>;
}
pub fn find_provider_dir(
    name: &str,
    catalog: &impl Catalog,
) -> Result<Option<ProviderDir>, SecretStoreRefused> {
    if name.is_empty()
        || name.len() > 128
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(SecretStoreRefused::InvalidName);
    }
    for (origin, root) in [
        (Origin::Bundled, Some(catalog.bundled_root())),
        (Origin::User, catalog.user_root()),
    ] {
        let Some(root) = root else { continue };
        if !root.is_absolute() || root.parent().is_none() {
            return Err(SecretStoreRefused::UnsafePath);
        }
        let directory = ProviderDir {
            name: name.to_owned(),
            path: root.join(name),
            origin,
        };
        if catalog.registered(&directory)? {
            return Ok(Some(directory));
        }
    }
    Ok(None)
}
/// Selection is a scoped reference to a local registration, never an external provider proxy.
pub struct ProviderSelection {
    directory: ProviderDir,
}
impl ProviderSelection {
    pub fn directory(&self) -> &ProviderDir {
        &self.directory
    }
    pub fn recheck(&self, catalog: &impl Catalog) -> Result<(), SecretStoreRefused> {
        let current = load_secret_store(&self.directory.name, catalog)?
            .ok_or(SecretStoreRefused::Unavailable)?;
        if current.directory != self.directory {
            return Err(SecretStoreRefused::NameMismatch);
        }
        Ok(())
    }
}
pub fn load_secret_store(
    name: &str,
    catalog: &impl Catalog,
) -> Result<Option<ProviderSelection>, SecretStoreRefused> {
    let Some(directory) = find_provider_dir(name, catalog)? else {
        return Ok(None);
    };
    if catalog.disabled(&directory)? {
        return Err(SecretStoreRefused::Disabled);
    }
    if directory.origin == Origin::User {
        if catalog.removed_from_catalog(&directory)? {
            return Err(SecretStoreRefused::Removed);
        }
        if !catalog.in_process_allowed(&directory)? {
            return Err(SecretStoreRefused::Isolation);
        }
    }
    Ok(Some(ProviderSelection { directory }))
}

crate::native::failure::named! {
    SecretStoreRefused: ["RuntimeError", "Exception"],
}
