use sha2::{Digest, Sha256};
use std::{ffi::OsString, fs::File, io::Read, path::Path};

pub const MODEL_FILES: [(&str, &str); 2] = [
    (
        "ggml-base.bin",
        "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
    ),
    (
        "ggml-silero-v6.2.0.bin",
        "2aa269b785eeb53a82983a20501ddf7c1d9c48e33ab63a41391ac6c9f7fb6987",
    ),
];
pub fn ensure_whisper_cpp_models(home: &Path, model: &str) -> Result<(), String> {
    if model != "base" {
        return Err("whisper.cpp requires base".into());
    }
    for (name, expected) in MODEL_FILES {
        let path = home.join("cache/whisper.cpp").join(name);
        if path.is_symlink() || !path.is_file() {
            return Err(format!("Missing regular model file {name}"));
        }
        let mut input = File::open(path).map_err(|e| e.to_string())?;
        let mut hash = Sha256::new();
        let mut buf = [0u8; 32768];
        loop {
            let n = input.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            hash.update(&buf[..n]);
        }
        if format!("{:x}", hash.finalize()) != expected {
            return Err(format!("Model checksum mismatch for {name}"));
        }
    }
    Ok(())
}
pub fn whisper_cpp_command(
    home: &Path,
    binary: &Path,
    input: &Path,
    output: &Path,
    language: &str,
) -> Result<Vec<OsString>, String> {
    let lang =
        super::local::normalize_local_stt_language(language, None).ok_or("Invalid language")?;
    ensure_whisper_cpp_models(home, "base")?;
    let dir = home.join("cache/whisper.cpp");
    let mut args: Vec<OsString> = vec![
        binary.into(),
        "-m".into(),
        dir.join(MODEL_FILES[0].0).into(),
        "-f".into(),
        input.into(),
        "-l".into(),
        lang.into(),
    ];
    args.extend(
        [
            "-t", "4", "-bs", "5", "-bo", "5", "-ng", "-nt", "-otxt", "-of",
        ]
        .map(OsString::from),
    );
    args.push(output.join("transcript").into());
    args.extend(["--vad", "-vm"].map(OsString::from));
    args.push(dir.join(MODEL_FILES[1].0).into());
    args.extend(["-vsd", "500"].map(OsString::from));
    Ok(args)
}
