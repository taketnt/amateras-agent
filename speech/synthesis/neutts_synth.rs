use super::delivery::wrap_pcm_as_wav;
pub fn write_wav(samples: &[f32], rate: u32) -> Result<Vec<u8>, &'static str> {
    let pcm: Vec<_> = samples
        .iter()
        .flat_map(|v| ((v.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes())
        .collect();
    wrap_pcm_as_wav(&pcm, rate, 1, 2)
}
pub struct Reference<'a> {
    pub audio: &'a [u8],
    pub transcript: &'a str,
    pub model: &'a str,
    pub device: &'a str,
}
impl Reference<'_> {
    pub fn backbone_device(&self) -> &str {
        if self.device == "cuda" {
            "gpu"
        } else {
            self.device
        }
    }
    pub fn codec_repo(&self) -> &str {
        "neuphonic/neucodec"
    }
}
pub fn synthesize(
    text: &str,
    mut reference: Reference<'_>,
    approved_local: impl FnOnce(&str, &Reference<'_>) -> Result<Vec<f32>, &'static str>,
) -> Result<Vec<u8>, &'static str> {
    reference.transcript = reference.transcript.trim_start_matches('\u{feff}').trim();
    if reference.audio.is_empty() || reference.transcript.is_empty() || text.trim().is_empty() {
        return Err("missing speech input");
    }
    let samples = approved_local(text, &reference)?;
    write_wav(&samples, 24000)
}
