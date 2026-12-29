use serde_json::Value;
use std::path::Path;
pub const FALLBACK_MAX_TEXT_LENGTH: usize = 4000;
pub fn resolve_max_text_length(provider: &str, cfg: &Value) -> usize {
    let key = provider.trim().to_ascii_lowercase();
    if key.is_empty() {
        return FALLBACK_MAX_TEXT_LENGTH;
    }
    let c = &cfg[&key];
    if let Some(n) = c["max_text_length"]
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .filter(|n| *n > 0)
    {
        return n;
    }
    match key.as_str() {
        "openai" => 4096,
        "piper" => 5000,
        "neutts" | "kittentts" => 2000,
        "elevenlabs" => match c["model_id"].as_str().unwrap_or("").trim() {
            "eleven_v3" | "eleven_ttv_v3" => 5000,
            "eleven_flash_v2" => 30000,
            "eleven_flash_v2_5" => 40000,
            _ => 10000,
        },
        _ => FALLBACK_MAX_TEXT_LENGTH,
    }
}
pub struct AudioDeliveryProfile {
    pub platform: String,
    pub max_file_bytes: u64,
    pub safety_ratio: f64,
}
impl AudioDeliveryProfile {
    pub fn target_file_bytes(&self) -> u64 {
        ((self.max_file_bytes as f64 * self.safety_ratio) as u64).max(1)
    }
}
pub fn resolve_audio_delivery_profile(platform: &str, cfg: &Value) -> AudioDeliveryProfile {
    let mut platform = platform.trim().to_ascii_lowercase();
    if platform.is_empty() {
        platform = "default".into();
    }
    let v = &cfg["delivery_profiles"][&platform];
    AudioDeliveryProfile {
        platform,
        max_file_bytes: v["max_file_bytes"]
            .as_u64()
            .filter(|x| *x > 0)
            .unwrap_or(10 * 1024 * 1024),
        safety_ratio: v["safety_ratio"]
            .as_f64()
            .filter(|x| *x > 0.0 && *x <= 1.0)
            .unwrap_or(0.85),
    }
}
fn pack<'a>(pieces: impl Iterator<Item = &'a str>, cap: usize) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut used = 0;
    for piece in pieces {
        let n = piece.chars().count();
        if !current.is_empty() && used + n + 1 > cap {
            result.push(std::mem::take(&mut current));
            used = 0;
        }
        if n > cap {
            result.extend(
                piece
                    .chars()
                    .collect::<Vec<_>>()
                    .chunks(cap)
                    .map(|c| c.iter().collect::<String>()),
            );
            continue;
        }
        if used > 0 {
            current.push(' ');
            used += 1;
        }
        current.push_str(piece);
        used += n;
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}
pub fn split_text_for_tts(text: &str, max_chars: usize) -> Vec<String> {
    let cap = if max_chars == 0 {
        FALLBACK_MAX_TEXT_LENGTH
    } else {
        max_chars
    };
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut start = 0;
    let mut pieces = vec![];
    for (i, c) in normalized.char_indices() {
        if c == ' ' && normalized[..i].ends_with(['.', '!', '?', ',', ';', ':']) {
            pieces.extend(pack(normalized[start..i].split_whitespace(), cap));
            start = i + 1;
        }
    }
    pieces.extend(pack(normalized[start..].split_whitespace(), cap));
    pack(pieces.iter().map(String::as_str), cap)
}
pub fn wrap_pcm_as_wav(
    pcm: &[u8],
    rate: u32,
    channels: u16,
    width: u16,
) -> Result<Vec<u8>, &'static str> {
    let block = channels
        .checked_mul(width)
        .filter(|v| *v > 0)
        .ok_or("invalid block")?;
    let size = u32::try_from(pcm.len())
        .ok()
        .filter(|n| *n <= u32::MAX - 36)
        .ok_or("oversized PCM")?;
    let byte_rate = rate
        .checked_mul(block.into())
        .filter(|n| *n > 0)
        .ok_or("invalid rate")?;
    if width > 4 || pcm.len() % usize::from(block) != 0 {
        return Err("invalid PCM layout");
    }
    let mut wav = b"RIFF".to_vec();
    wav.extend((size + 36).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(channels.to_le_bytes());
    wav.extend(rate.to_le_bytes());
    wav.extend(byte_rate.to_le_bytes());
    wav.extend(block.to_le_bytes());
    wav.extend((width * 8).to_le_bytes());
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    wav.extend(pcm);
    Ok(wav)
}
pub fn sniff_audio_container(b: &[u8]) -> &'static str {
    if b.starts_with(b"OggS") {
        "ogg"
    } else if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WAVE") {
        "wav"
    } else if b.starts_with(b"fLaC") {
        "flac"
    } else if b.get(4..8) == Some(b"ftyp") {
        "m4a"
    } else if b.starts_with(b"ID3")
        || (b.first() == Some(&255) && b.get(1).is_some_and(|v| v & 224 == 224))
    {
        "mp3"
    } else {
        "unknown"
    }
}
pub fn repair_ogg_container(name: &str, data: &[u8]) -> String {
    let format = sniff_audio_container(data);
    if name.ends_with(".ogg") && !matches!(format, "ogg" | "unknown") {
        format!("{}.{format}", &name[..name.len() - 4])
    } else {
        name.into()
    }
}
#[derive(Clone)]
pub struct AudioFile {
    pub path: String,
    pub size: u64,
}
fn suffix(path: &str) -> String {
    Path::new(path)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}
pub fn pack_audio_files_for_delivery<'a>(
    files: &'a [AudioFile],
    profile: &AudioDeliveryProfile,
) -> Vec<&'a [AudioFile]> {
    let mut start = 0;
    let mut groups = vec![];
    let mut used = 0u64;
    for (i, f) in files.iter().enumerate() {
        if i > start
            && (used.saturating_add(f.size) > profile.target_file_bytes()
                || suffix(&f.path) != suffix(&files[start].path))
        {
            groups.push(&files[start..i]);
            start = i;
            used = 0;
        }
        used = used.saturating_add(f.size);
    }
    if start < files.len() {
        groups.push(&files[start..]);
    }
    groups
}
pub struct Delivery {
    pub outputs: Vec<(AudioFile, String)>,
    pub combined: bool,
    pub discarded: Vec<AudioFile>,
}
pub fn build_audio_delivery_files(
    files: &[AudioFile],
    output: &str,
    profile: &AudioDeliveryProfile,
    mut combine: impl FnMut(&[AudioFile]) -> Option<AudioFile>,
) -> Result<Delivery, &'static str> {
    if files.is_empty() || files.iter().any(|f| f.size > profile.max_file_bytes) {
        return Err("no audio or oversized audio");
    }
    let mut queue = pack_audio_files_for_delivery(files, profile);
    queue.reverse();
    let mut packed = vec![];
    let mut discarded = vec![];
    let mut combined = false;
    while let Some(group) = queue.pop() {
        if group.len() > 1 {
            if let Some(f) = combine(group) {
                if f.size <= profile.max_file_bytes {
                    packed.push(f);
                    combined = true;
                } else {
                    discarded.push(f);
                    let (a, b) = group.split_at(group.len() / 2);
                    queue.push(b);
                    queue.push(a);
                }
                continue;
            }
        }
        packed.extend_from_slice(group);
    }
    let multiple = packed.len() > 1;
    let base = Path::new(output);
    let stem = base
        .file_stem()
        .and_then(|v| v.to_str())
        .ok_or("invalid output")?;
    let outputs = packed
        .into_iter()
        .enumerate()
        .map(|(i, f)| {
            let dest = if multiple {
                let ext = Path::new(&f.path)
                    .extension()
                    .or_else(|| base.extension())
                    .and_then(|s| s.to_str())
                    .map(|s| format!(".{s}"))
                    .unwrap_or_default();
                base.with_file_name(format!("{stem}.part{:02}{ext}", i + 1))
                    .to_string_lossy()
                    .into_owned()
            } else {
                output.into()
            };
            (f, dest)
        })
        .collect();
    Ok(Delivery {
        outputs,
        combined,
        discarded,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn split_unicode() {
        assert_eq!(split_text_for_tts("あいうえお", 2), ["あい", "うえ", "お"]);
        assert_eq!(split_text_for_tts("A. B. C.", 5), ["A. B.", "C."]);
    }
}
