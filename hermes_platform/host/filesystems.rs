//! Mount table identity and filesystem classification.
use std::path::Path;
#[derive(Default)]
pub struct MountTableWatch {
    pid: Option<u32>,
    generation: u64,
    last: Option<String>,
}
impl MountTableWatch {
    pub fn observe(&mut self, pid: u32, table: Option<String>) -> Option<u64> {
        let Some(table) = table else {
            self.pid = None;
            self.last = None;
            return None;
        };
        if self.pid != Some(pid) || self.last.as_ref() != Some(&table) {
            self.generation = self.generation.checked_add(1)?;
            self.pid = Some(pid);
            self.last = Some(table);
        }
        Some(self.generation)
    }
    pub fn generation(&mut self) -> Option<u64> {
        self.observe(
            std::process::id(),
            std::fs::read_to_string("/proc/self/mountinfo").ok(),
        )
    }
}
pub fn fs_type_from_mountinfo(table: &str, major: u64, minor: u64) -> Option<String> {
    let device = format!("{major}:{minor}");
    table.lines().find_map(|line| {
        let (head, tail) = line.split_once(" - ")?;
        if head.split_whitespace().nth(2) != Some(device.as_str()) {
            return None;
        }
        tail.split(' ')
            .next()
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
    })
}
pub fn filesystem_type(
    path: &Path,
    darwin_statfs: impl FnOnce(&Path) -> Option<String>,
) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        let _ = darwin_statfs;
        let dev = path.metadata().ok()?.dev();
        let major = ((dev >> 8) & 0xfff) | ((dev >> 32) & 0xfffff000);
        let minor = (dev & 0xff) | ((dev >> 12) & 0xffffff00);
        fs_type_from_mountinfo(
            &std::fs::read_to_string("/proc/self/mountinfo").ok()?,
            major,
            minor,
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        if cfg!(target_os = "macos") {
            darwin_statfs(path).map(|s| s.to_ascii_lowercase())
        } else {
            None
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn table_generation_and_exact_device() {
        let table = "1 2 8:10 / / rw - EXT4 x rw\n2 3 8:1 / /a rw - APFS x rw";
        assert_eq!(fs_type_from_mountinfo(table, 8, 1).as_deref(), Some("apfs"));
        let mut watch = MountTableWatch::default();
        assert_eq!(watch.observe(1, Some(table.into())), Some(1));
        assert_eq!(watch.observe(1, Some(table.into())), Some(1));
        assert_eq!(watch.observe(2, Some(table.into())), Some(2));
        assert_eq!(watch.observe(2, None), None);
        assert_eq!(watch.observe(2, Some(table.into())), Some(3));
    }
}
