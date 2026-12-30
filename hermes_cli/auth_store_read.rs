//! Read a local credential store without logging its contents.
use std::{
    collections::hash_map::RandomState, fs, hash::BuildHasher, io, path::Path, thread,
    time::Duration,
};

const RETRY_MS: [u64; 6] = [20, 40, 80, 100, 100, 100];

fn retry_read(
    windows: bool,
    mut read: impl FnMut() -> io::Result<String>,
    mut wait: impl FnMut(Duration),
) -> io::Result<String> {
    for delay in RETRY_MS {
        match read() {
            Err(e) if windows && e.kind() == io::ErrorKind::PermissionDenied => {
                let jitter = RandomState::new().hash_one(delay) % (delay * 500 + 1);
                wait(Duration::from_micros(delay * 1000 + jitter));
            }
            result => return result,
        }
    }
    read()
}

pub fn read_store_text(path: &Path) -> io::Result<String> {
    let mut text = retry_read(cfg!(windows), || fs::read_to_string(path), thread::sleep)?;
    if text.starts_with('\u{feff}') {
        text.remove(0);
    }
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_windows_permission_errors_retry() {
        for (windows, kind, expected) in [
            (true, io::ErrorKind::PermissionDenied, 6),
            (false, io::ErrorKind::PermissionDenied, 0),
            (true, io::ErrorKind::NotFound, 0),
        ] {
            let mut waits = Vec::new();
            let mut attempts = 0;
            let result = retry_read(
                windows,
                || {
                    attempts += 1;
                    Err(kind.into())
                },
                |delay| waits.push(delay),
            );
            assert_eq!(result.unwrap_err().kind(), kind);
            assert_eq!(waits.len(), expected);
            assert_eq!(attempts, expected + 1);
            for (wait, ms) in waits.into_iter().zip(RETRY_MS) {
                assert!((ms * 1000..=ms * 1500).contains(&(wait.as_micros() as u64)));
            }
        }
    }

    #[test]
    fn transient_hold_recovers() {
        let mut first = true;
        let result = retry_read(
            true,
            || {
                if std::mem::take(&mut first) {
                    Err(io::ErrorKind::PermissionDenied.into())
                } else {
                    Ok(String::new())
                }
            },
            |_| {},
        );
        assert_eq!(result.unwrap(), "");
    }
}

#[test]
fn store_text_reads_bom_and_universal_newlines() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "aa-text-{}-{}-{}",
        std::process::id(),
        crate::cron::jobs_time::now_epoch(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("example.txt");
    fs::write(&file, "\u{feff}あ\r\nb\rc\n").unwrap();
    assert_eq!(read_store_text(&file).unwrap(), "あ\nb\nc\n");
    fs::write(&file, [255]).unwrap();
    assert_eq!(
        read_store_text(&file).unwrap_err().kind(),
        io::ErrorKind::InvalidData
    );
    fs::remove_file(file).unwrap();
    fs::remove_dir(dir).unwrap();
}
