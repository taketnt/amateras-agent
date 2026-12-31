use serde_json::Value;

/// Detection is supplied by the configured local runtime.
pub fn configure_ollama_num_ctx(
    model_cfg: &Value,
    context_length: Option<u64>,
    local: bool,
    detect: impl FnOnce() -> Option<u64>,
) -> Option<u64> {
    let setting = &model_cfg["ollama_num_ctx"];
    if let Some(explicit) = setting
        .as_u64()
        .or_else(|| setting.as_str()?.trim().parse().ok())
    {
        return Some(explicit);
    }
    if !local {
        return None;
    }
    let detected = detect().filter(|n| *n > 0)?;
    Some(match context_length {
        Some(limit) if setting.is_null() && limit > 0 => detected.min(limit),
        _ => detected,
    })
}

pub fn clamp_compressor_to_ollama_num_ctx(window: &mut u64, num_ctx: Option<u64>) -> bool {
    if let Some(n) = num_ctx.filter(|&n| n > 0 && n < *window) {
        *window = n;
        return true;
    }
    false
}

crate::hermes_cli::config::readers! {
    ModelCfg {
        ollama_num_ctx,
    }
}
