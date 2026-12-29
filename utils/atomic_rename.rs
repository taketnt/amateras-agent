//! Exclusive publication for regular files on a filesystem supporting hard links.
use std::{fs, io, path::Path};
pub fn publish_file_exclusive(tmp_path: &Path, dest: &Path) -> io::Result<bool> {
    if !tmp_path.symlink_metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected regular file",
        ));
    }
    match fs::hard_link(tmp_path, dest) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(e),
    }
}
/// Destination creation is atomic. A crash before unlink can leave both names.
pub fn rename_noreplace(src: &Path, dst: &Path) -> io::Result<bool> {
    if !publish_file_exclusive(src, dst)? {
        return Ok(false);
    }
    fs::remove_file(src)?;
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn competing_writers_publish_only_once() {
        let dir = std::env::temp_dir().join(format!("amateras-publish-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let dst = dir.join("published");
        let files = [dir.join("one"), dir.join("two")];
        for (i, p) in files.iter().enumerate() {
            fs::write(p, [i as u8]).unwrap()
        }
        let won = std::thread::scope(|scope| {
            let jobs = files
                .each_ref()
                .map(|src| scope.spawn(|| rename_noreplace(src, &dst).unwrap()));
            jobs.map(|j| j.join().unwrap())
        });
        assert_ne!(won[0], won[1]);
        assert_eq!(fs::read(dst).unwrap(), [won[1] as u8]);
        for (p, winner) in files.iter().zip(won) {
            assert_ne!(p.exists(), winner)
        }
        fs::remove_dir_all(dir).unwrap()
    }
}
