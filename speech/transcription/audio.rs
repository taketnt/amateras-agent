use super::settings::{config_number, MAX_FILE_SIZE, SUPPORTED_FORMATS};
use crate::utils::booleans::parse_bool;
use serde_json::Value;
use std::path::Path;

pub fn validate_audio_file(path: &Path, enforce_size_limit: bool) -> Result<u64, String> {
    let metadata = path
        .symlink_metadata()
        .map_err(|e| format!("Failed to access file: {e}"))?;
    if !metadata.is_file() {
        return Err("Expected a regular audio file".into());
    }
    let size = metadata.len();
    if enforce_size_limit && size > MAX_FILE_SIZE {
        return Err(format!(
            "File too large: {:.1}MB (max {}MB)",
            size as f64 / 1048576.,
            MAX_FILE_SIZE / 1048576
        ));
    }
    let ext = format!(
        ".{}",
        path.extension()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase()
    );
    if !SUPPORTED_FORMATS.contains(&ext.as_str()) {
        return Err(format!("Unsupported audio format: {ext}"));
    }
    Ok(size)
}
pub fn cloud_trim_settings(cfg: &Value) -> (bool, i64, u64) {
    (
        parse_bool(&cfg["cloud_trim_silence"], true),
        config_number(cfg, "cloud_trim_threshold_db", -40.) as i64,
        config_number(cfg, "cloud_trim_keep_ms", 300.) as u64,
    )
}
pub fn accept_trim(cfg: &Value, original: f64, trimmed: f64) -> bool {
    let (enabled, _, keep) = cloud_trim_settings(cfg);
    enabled
        && original.is_finite()
        && original >= 12.
        && trimmed >= (keep as f64 / 500.).max(0.3)
        && trimmed <= original * 0.9
}
/// Arguments for a host-approved encoder. Paths must reference local scratch files.
pub fn encode_args(
    input: &Path,
    output: &Path,
    cfg: &Value,
    seconds: f64,
) -> Result<Vec<std::ffi::OsString>, String> {
    if !input.is_absolute() || !output.is_absolute() || output.exists() || output.is_symlink() {
        return Err("Invalid local transcode paths".into());
    }
    let mut args: Vec<std::ffi::OsString> = vec![
        "-n".into(),
        "-protocol_whitelist".into(),
        "file".into(),
        "-i".into(),
        input.into(),
    ];
    let (trim, db, keep) = cloud_trim_settings(cfg);
    if trim && seconds.is_finite() && seconds >= 12. {
        let s = keep as f64 / 1000.;
        args.push("-af".into());
        args.push(format!("silenceremove=start_periods=1:start_threshold={db}dB:start_silence={s}:stop_periods=-1:stop_threshold={db}dB:stop_silence={s}").into());
    }
    args.extend(
        [
            "-vn",
            "-ac",
            "1",
            "-ar",
            "16000",
            "-c:a",
            "aac",
            "-b:a",
            "32k",
            "-movflags",
            "+faststart",
        ]
        .map(std::ffi::OsString::from),
    );
    args.push(output.into());
    Ok(args)
}
