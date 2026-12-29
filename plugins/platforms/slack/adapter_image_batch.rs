//! Build upload entries using only media supplied by the host.
//! The host enforces local file permissions, network policy, redirects and byte limits.
use std::path::PathBuf;
#[derive(Debug, PartialEq, Eq)]
pub enum Upload {
    Local { file: PathBuf, filename: String },
    Remote { content: Vec<u8>, filename: String },
}
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImageBatch {
    pub uploads: Vec<Upload>,
    pub alt_texts: Vec<String>,
    pub refused: Vec<(String, String)>,
}

/// Local resolver receives the raw path without file:// and must decode it before authorizing it.
/// Remote resolver returns content type and bounded data, or None for any refusal or failure.
pub fn collect_image_uploads(
    chunk: &[(String, String)],
    mut local: impl FnMut(&str) -> Option<PathBuf>,
    mut remote: impl FnMut(&str) -> Option<(String, Vec<u8>)>,
) -> ImageBatch {
    let mut batch = ImageBatch::default();
    for (url, alt) in chunk {
        let upload = if let Some(raw) = url.strip_prefix("file://") {
            if !alt.is_empty() {
                batch.alt_texts.push(alt.clone())
            }
            let Some(file) = local(raw) else { continue };
            let Some(name) = file.file_name() else {
                continue;
            };
            Upload::Local {
                filename: name.to_string_lossy().into_owned(),
                file,
            }
        } else {
            let Some((ct, content)) = remote(url) else {
                batch.refused.push((url.clone(), alt.clone()));
                continue;
            };
            if !alt.is_empty() {
                batch.alt_texts.push(alt.clone())
            }
            let ext = [
                ("jpeg", "jpg"),
                ("jpg", "jpg"),
                ("gif", "gif"),
                ("webp", "webp"),
            ]
            .into_iter()
            .find_map(|(key, ext)| ct.contains(key).then_some(ext))
            .unwrap_or("png");
            Upload::Remote {
                content,
                filename: format!("image_{}.{ext}", batch.uploads.len()),
            }
        };
        batch.uploads.push(upload);
    }
    batch
}
