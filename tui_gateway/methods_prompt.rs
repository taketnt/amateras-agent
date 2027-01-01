//! PDF input for subscribed conversations. Source selection, rendering and
//! agent-visible paths are owned by the embedding host, never the wire.
use super::prompt_attachments::{decode_inline, sanitize_name};
use crate::gateway::{
    session_controls::AuthorityConnection,
    session_images::{image_size, SessionMedia},
    session_ingress_media::{private_dir, publish, read_staged, ATTACHMENT_LIMIT},
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

pub const PDF_ATTACH_MAX_BYTES: usize = 50 * 1024 * 1024;
pub const PDF_ATTACH_MAX_PAGES: u32 = 25;
const PAGE_BYTES: u64 = 25 * 1024 * 1024;
const OUTPUT_BYTES: u64 = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfError {
    Permission,
    Parameters,
    Source,
    Payload,
    TooLarge,
    TooMany,
    Unavailable,
    Timeout,
    Render,
    Storage,
}
impl PdfError {
    pub fn code(self) -> i32 {
        match self {
            Self::Permission => 4001,
            Self::Parameters => 4015,
            Self::Source => 4016,
            Self::Payload => 4017,
            Self::TooLarge => 4018,
            Self::TooMany => 4019,
            Self::Unavailable | Self::Timeout | Self::Render => 5028,
            Self::Storage => 5000,
        }
    }
    pub fn message(self) -> &'static str {
        match self {
            Self::Permission => "permission_denied",
            Self::Parameters => "invalid PDF source or page range",
            Self::Source => "PDF not selected or unreadable",
            Self::Payload => "invalid PDF payload",
            Self::TooLarge => "PDF or rendered pages exceed byte limit",
            Self::TooMany => "page range or attachment count exceeds limit",
            Self::Unavailable => "pdftoppm not installed (poppler-utils package required)",
            Self::Timeout => "pdftoppm timed out",
            Self::Render => "PDF rendering failed",
            Self::Storage => "storage_unavailable",
        }
    }
}
type Result<T> = std::result::Result<T, PdfError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PageRange {
    first: u32,
    last: u32,
}
impl PageRange {
    pub fn parse(p: &Value) -> Result<Self> {
        if !p.is_object() {
            return Err(PdfError::Parameters);
        }
        let page = |v: &Value| -> Result<u32> {
            v.as_u64()
                .filter(|n| *n <= i32::MAX as u64)
                .map(|n| n as u32)
                .ok_or(PdfError::Parameters)
        };
        let first = if p["first_page"].is_null() {
            1
        } else {
            page(&p["first_page"])?.max(1)
        };
        let last = if p["last_page"].is_null() {
            (first + PDF_ATTACH_MAX_PAGES - 1).min(i32::MAX as u32)
        } else {
            page(&p["last_page"])?
        };
        if last < first {
            return Err(PdfError::Parameters);
        }
        if last - first >= PDF_ATTACH_MAX_PAGES {
            return Err(PdfError::TooMany);
        }
        Ok(Self { first, last })
    }
    pub fn first(self) -> u32 {
        self.first
    }
    pub fn last(self) -> u32 {
        self.last
    }
}

pub struct RenderedPdf {
    pub total: Option<u32>,
    pub pages: Vec<(u32, Vec<u8>)>,
}
pub trait PdfRenderer: Send + Sync {
    fn render(&self, pdf: &[u8], range: PageRange) -> Result<RenderedPdf>;
    /// Map a retained copy into the receiving agent's filesystem, if allowed.
    fn visible_path(&self, _stored: &Path) -> Option<String> {
        None
    }
}

pub fn decode_pdf(raw: &str) -> Result<Vec<u8>> {
    let raw = raw.trim();
    if raw
        .get(..5)
        .is_some_and(|s| s.eq_ignore_ascii_case("data:"))
    {
        let (header, _) = raw.split_once(',').ok_or(PdfError::Payload)?;
        if !header.eq_ignore_ascii_case("data:application/pdf;base64") {
            return Err(PdfError::Payload);
        }
    }
    let data = decode_inline(raw, Some(PDF_ATTACH_MAX_BYTES)).map_err(|status| {
        if status == 413 {
            PdfError::TooLarge
        } else {
            PdfError::Payload
        }
    })?;
    if !data.starts_with(b"%PDF-") {
        return Err(PdfError::Payload);
    }
    Ok(data)
}

pub fn page_total(info: &str) -> Option<u32> {
    info.lines().find_map(|line| {
        let value = line.strip_prefix("Pages:")?.trim();
        if !value.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        value.parse::<u32>().ok().filter(|n| *n > 0)
    })
}

struct Source {
    label: String,
    data: Vec<u8>,
}

/// Per-subscription snapshots. A path in a request is only a lookup key.
pub struct PdfAttachments {
    renderer: Box<dyn PdfRenderer>,
    originals: Option<PathBuf>,
    selected: HashMap<String, Source>,
}
impl PdfAttachments {
    pub fn new(renderer: impl PdfRenderer + 'static, originals: Option<&Path>) -> Result<Self> {
        let originals = originals
            .map(|dir| {
                if !dir.is_absolute() {
                    return Err(PdfError::Source);
                }
                private_dir(dir).map_err(|_| PdfError::Storage)
            })
            .transpose()?;
        Ok(Self {
            renderer: Box::new(renderer),
            originals,
            selected: Default::default(),
        })
    }
    pub fn select(&mut self, path: &Path) -> Result<()> {
        let key = path.to_str().ok_or(PdfError::Source)?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or(PdfError::Source)?;
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("pdf"))
            || !path.is_absolute()
        {
            return Err(PdfError::Source);
        }
        let parent = path.parent().ok_or(PdfError::Source)?;
        let size = path.symlink_metadata().map_err(|_| PdfError::Source)?.len();
        let used = self
            .selected
            .iter()
            .filter(|(k, _)| k.as_str() != key)
            .map(|(_, v)| v.data.len())
            .sum::<usize>();
        let left = PDF_ATTACH_MAX_BYTES.saturating_sub(used) as u64;
        if size > left {
            return Err(PdfError::TooLarge);
        }
        if self.selected.len() >= 64 && !self.selected.contains_key(key) {
            return Err(PdfError::TooMany);
        }
        let data = read_staged(path, parent, left).map_err(|_| PdfError::Source)?;
        if !data.starts_with(b"%PDF-") {
            return Err(PdfError::Payload);
        }
        self.selected.insert(
            key.into(),
            Source {
                label: sanitize_name(name),
                data,
            },
        );
        Ok(())
    }
    pub fn forget(&mut self, path: &Path) -> bool {
        path.to_str()
            .is_some_and(|s| self.selected.remove(s).is_some())
    }
    fn note(&self, pdf: &[u8], total: Option<u32>, first: u32, count: usize) -> String {
        let Some(total) = total.filter(|n| *n as usize > count) else {
            return format!("{count} page(s)");
        };
        let last = first + count as u32 - 1;
        let mut note = format!("pages {first}-{last} of {total} attached as images");
        if let Some(root) = &self.originals {
            let path = root.join(format!("pdf_{:x}.pdf", Sha256::digest(pdf)));
            if publish(&path, pdf).is_ok() {
                if let Some(visible) = self
                    .renderer
                    .visible_path(&path)
                    .filter(|v| !v.trim().is_empty() && !v.contains(char::is_control))
                {
                    note.push_str(&format!("; read_file the full PDF at {visible}"));
                }
            }
        }
        note
    }
    pub(crate) fn attach(
        &self,
        c: &mut AuthorityConnection,
        media: &SessionMedia,
        p: &Value,
        explicit: bool,
    ) -> Result<Value> {
        let sid = c
            .session(p, "session:submit")
            .map_err(|_| PdfError::Permission)?;
        let range = PageRange::parse(p)?;
        let raw = ["content_base64", "data"]
            .iter()
            .find_map(|k| p[*k].as_str().map(str::trim).filter(|s| !s.is_empty()));
        let uploaded;
        let src = if let Some(raw) = raw {
            let label = p["filename"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("uploaded.pdf");
            uploaded = Source {
                label: sanitize_name(label),
                data: decode_pdf(raw)?,
            };
            &uploaded
        } else {
            let key = p["path"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or(PdfError::Parameters)?;
            self.selected.get(key).ok_or(PdfError::Source)?
        };
        let available = ATTACHMENT_LIMIT.saturating_sub(c.staged(sid).len());
        if !explicit && available == 0 {
            return Err(PdfError::TooMany);
        }
        let mut rendered = self.renderer.render(&src.data, range)?;
        rendered.validate(range)?;
        let n = rendered.pages.len();
        if !explicit && n > available {
            return Err(PdfError::TooMany);
        }
        let mut pages = Vec::with_capacity(n);
        for (number, png) in rendered.pages {
            pages.push(
                media
                    .pdf_page(c, sid, number, png)
                    .map_err(|_| PdfError::Storage)?,
            );
        }
        let count = if explicit {
            n
        } else {
            let refs = pages
                .iter()
                .map(|page| json!({"path":page["path"],"mime":"image/png"}))
                .collect();
            c.stage_batch(sid, refs).map_err(|_| PdfError::TooMany)?;
            c.staged(sid)
                .iter()
                .filter(|v| v["mime"].as_str().is_some_and(|s| s.starts_with("image/")))
                .count()
        };
        let note = self.note(&src.data, rendered.total, range.first, n);
        Ok(
            json!({"attached":true,"filename":src.label,"pages_attached":n,"pages":pages,
            "count":count,"text":format!("[User attached PDF: {} ({note})]",src.label)}),
        )
    }
}

// A successful exit can still leave a short or interrupted output file.
// Check chunk boundaries without inflating the image in the gateway.
fn complete_png(png: &[u8]) -> bool {
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") || image_size(png).is_none() {
        return false;
    }
    let mut input = &png[8..];
    let mut data = false;
    let mut first = true;
    while input.len() >= 12 {
        let len = u32::from_be_bytes([input[0], input[1], input[2], input[3]]) as usize;
        if len > input.len() - 12 {
            return false;
        }
        match &input[4..8] {
            b"IHDR" if !first => return false,
            b"IDAT" => data |= len > 0,
            b"IEND" => return data && input == b"\0\0\0\0IEND\xaeB\x60\x82",
            _ => {}
        }
        first = false;
        input = &input[12 + len..];
    }
    false
}
impl RenderedPdf {
    fn validate(&mut self, range: PageRange) -> Result<()> {
        if self.pages.is_empty() || self.pages.len() > (range.last - range.first + 1) as usize {
            return Err(PdfError::Render);
        }
        self.pages.sort_unstable_by_key(|p| p.0);
        let mut remaining = OUTPUT_BYTES;
        for (i, (number, png)) in self.pages.iter().enumerate() {
            if *number != range.first + i as u32 || self.total.is_some_and(|total| *number > total)
            {
                return Err(PdfError::Render);
            }
            let len = png.len() as u64;
            if len > PAGE_BYTES || len > remaining {
                return Err(PdfError::TooLarge);
            }
            remaining -= len;
            if !complete_png(png) {
                return Err(PdfError::Render);
            }
        }
        Ok(())
    }
}
/// Host-configured Poppler executables. No PATH lookup, shell command or
/// caller-controlled options. All outputs live under a private working tree.
pub struct Poppler {
    executable: PathBuf,
    info: Option<PathBuf>,
    scratch: PathBuf,
    render_timeout: Duration,
    info_timeout: Duration,
}
static NEXT: AtomicU64 = AtomicU64::new(0);
struct WorkDir(PathBuf);
impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
impl WorkDir {
    fn create(root: &Path) -> Result<Self> {
        if root.canonicalize().ok().as_deref() != Some(root) {
            return Err(PdfError::Storage);
        }
        for _ in 0..64 {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let dir = root.join(format!("pdf_attach_{}_{id}", std::process::id()));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => return Ok(Self(dir)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                _ => return Err(PdfError::Storage),
            }
        }
        Err(PdfError::Storage)
    }
    fn run(&self, program: &Path, args: &[&str], timeout: Duration, out: Stdio) -> Result<()> {
        let mut cmd = Command::new(program);
        cmd.current_dir(&self.0)
            .args(args)
            .env_clear()
            .env("HOME", &self.0)
            .env("TMPDIR", &self.0)
            .env("TEMP", &self.0)
            .env("TMP", &self.0)
            .env("XDG_CACHE_HOME", &self.0)
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let start = Instant::now();
        let mut child = cmd.spawn().map_err(|_| PdfError::Unavailable)?;
        let error = loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return if status.success() {
                        Ok(())
                    } else {
                        Err(PdfError::Render)
                    }
                }
                Err(_) => break PdfError::Render,
                Ok(None) if start.elapsed() >= timeout => break PdfError::Timeout,
                Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            }
        };
        let _ = child.kill();
        let _ = child.wait();
        Err(error)
    }
    fn total(&self, info: &Path, timeout: Duration) -> Option<u32> {
        let path = self.0.join("info.txt");
        let file = File::create_new(&path).ok()?;
        self.run(info, &["input.pdf"], timeout, file.into()).ok()?;
        let data = read_staged(&path, &self.0, 65536).ok()?;
        page_total(&String::from_utf8_lossy(&data))
    }
    fn pages(&self, range: PageRange) -> Result<Vec<(u32, Vec<u8>)>> {
        let mut left = OUTPUT_BYTES;
        let mut pages = vec![];
        for entry in fs::read_dir(&self.0).map_err(|_| PdfError::Storage)? {
            let path = entry.map_err(|_| PdfError::Storage)?.path();
            let Some(digits) = path
                .file_name()
                .and_then(|s| s.to_str())
                .and_then(|s| s.strip_prefix("page-"))
                .and_then(|s| s.strip_suffix(".png"))
            else {
                continue;
            };
            if !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(PdfError::Render);
            }
            let page = digits.parse::<u32>().map_err(|_| PdfError::Render)?;
            if !(range.first..=range.last).contains(&page)
                || pages.len() >= PDF_ATTACH_MAX_PAGES as usize
            {
                return Err(PdfError::Render);
            }
            let cap = PAGE_BYTES.min(left);
            if path.symlink_metadata().map_err(|_| PdfError::Render)?.len() > cap {
                return Err(PdfError::TooLarge);
            }
            let bytes = read_staged(&path, &self.0, cap).map_err(|_| PdfError::Render)?;
            left -= bytes.len() as u64;
            pages.push((page, bytes));
        }
        Ok(pages)
    }
}
impl Poppler {
    pub fn new(executable: &Path, info: Option<&Path>, scratch: &Path) -> Result<Self> {
        if !executable.is_absolute() || info.is_some_and(|v| !v.is_absolute()) {
            return Err(PdfError::Unavailable);
        }
        if !scratch.is_absolute() {
            return Err(PdfError::Storage);
        }
        Ok(Self {
            executable: executable.into(),
            info: info.map(Path::to_path_buf),
            scratch: private_dir(scratch).map_err(|_| PdfError::Storage)?,
            render_timeout: Duration::from_secs(120),
            info_timeout: Duration::from_secs(20),
        })
    }
    pub fn with_timeouts(mut self, render: Duration, info: Duration) -> Self {
        self.render_timeout = self.render_timeout.min(render);
        self.info_timeout = self.info_timeout.min(info);
        self
    }
}
impl PdfRenderer for Poppler {
    fn render(&self, pdf: &[u8], range: PageRange) -> Result<RenderedPdf> {
        if pdf.len() > PDF_ATTACH_MAX_BYTES {
            return Err(PdfError::TooLarge);
        }
        if !pdf.starts_with(b"%PDF-") {
            return Err(PdfError::Payload);
        }
        let work = WorkDir::create(&self.scratch)?;
        publish(&work.0.join("input.pdf"), pdf).map_err(|_| PdfError::Storage)?;
        work.run(
            &self.executable,
            &[
                "-png",
                "-r",
                "150",
                "-f",
                &range.first.to_string(),
                "-l",
                &range.last.to_string(),
                "input.pdf",
                "page",
            ],
            self.render_timeout,
            Stdio::null(),
        )?;
        let mut rendered = RenderedPdf {
            total: None,
            pages: work.pages(range)?,
        };
        rendered.validate(range)?;
        rendered.total = self
            .info
            .as_deref()
            .and_then(|program| work.total(program, self.info_timeout))
            .filter(|n| rendered.pages.last().is_some_and(|p| p.0 <= *n));
        Ok(rendered)
    }
}
