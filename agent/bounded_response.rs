use std::{
    io::Read,
    sync::mpsc,
    time::{Duration, Instant},
};
pub const DEFAULT_ERROR_BODY_MAX_BYTES: usize = 64 * 1024;
pub const DEFAULT_ERROR_BODY_TIMEOUT: Duration = Duration::from_secs(10);
/// The abort callback should close the transport, including any pending read.
pub fn read_streaming_error_body(
    mut reader: impl Read + Send + 'static,
    max_bytes: usize,
    timeout: Duration,
    abort: impl FnOnce(),
) -> String {
    let start = Instant::now();
    let (send, recv) = mpsc::sync_channel(1);
    let task = std::thread::Builder::new()
        .name("bounded-error-body-read".into())
        .spawn(move || {
            let mut buf = [0; 8192];
            let mut remaining = max_bytes;
            while remaining > 0 {
                let size = remaining.min(buf.len());
                match reader.read(&mut buf[..size]) {
                    Ok(0) => break,
                    Ok(n) => {
                        remaining -= n;
                        if send.send(buf[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
    let mut out = Vec::new();
    if task.is_ok() {
        while start.elapsed() < timeout && out.len() < max_bytes {
            let Ok(bytes) = recv.recv_timeout(timeout.saturating_sub(start.elapsed())) else {
                break;
            };
            out.extend_from_slice(&bytes);
        }
    }
    drop(recv);
    abort();
    String::from_utf8_lossy(&out).into_owned()
}

pub const DEFAULT_ERROR_BODY_TIMEOUT_S: f64 = 10.0;

crate::native::inputs::required! {
    State {
        truncated,
    }
}

crate::native::inputs::assign! {
    State {
        set_truncated ["truncated"] => true,
    }
}
