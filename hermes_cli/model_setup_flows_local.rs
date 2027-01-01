//! Drive explicitly selected local-model jobs using the host's pinned engine.
use super::{
    chat_catalog::is_known_non_chat_model,
    local_runtime::binaries::{unavailable_reason, Packages},
};
use serde_json::Value;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(200);

pub fn local_models_available(host: &impl Packages, target: &str) -> bool {
    unavailable_reason(host, "cpu", target).is_none()
}

fn number(v: &Value) -> f64 {
    v.as_f64().unwrap_or_default()
}

fn field<'a>(row: &'a Value, name: &str) -> &'a str {
    row[name].as_str().unwrap_or_default()
}

fn yes(v: &Value, name: &str) -> bool {
    v[name] == true
}

fn gb(v: &Value) -> String {
    format!("{:.1} GB", number(v) / 1073741824.0)
}

pub fn progress_line(view: &Value) -> String {
    let mut line = format!(
        "  {}",
        view["detail"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("Starting")
    );
    if !matches!(
        field(view, "phase"),
        "starting" | "installing-runtime" | "downloading-runtime" | "downloading"
    ) {
        return line;
    }
    if number(&view["total_bytes"]) > 0.0 {
        line.push_str(&format!(
            "  {}%  {} / {}",
            number(&view["percent"]),
            gb(&view["done_bytes"]),
            gb(&view["total_bytes"])
        ));
    }
    let mb = number(&view["bytes_per_sec"]) / 1048576.0;
    if mb >= 1024.0 {
        line.push_str(&format!("  {:.1} GB/s", mb / 1024.0));
    } else if mb >= 10.0 {
        line.push_str(&format!("  {mb:.0} MB/s"));
    } else if mb > 0.0 {
        line.push_str(&format!("  {mb:.1} MB/s"));
    }
    if let Some(t) = view["eta_seconds"].as_u64() {
        if t >= 60 {
            line.push_str(&format!("  ~{}m{:02}s left", t / 60, t % 60));
        } else {
            line.push_str(&format!("  ~{t}s left"));
        }
    }
    line
}

#[derive(Debug, PartialEq, Eq)]
pub enum Action<'a> {
    Quickstart(&'a str),
    InstallRuntime,
    Activate {
        model_id: &'a str,
        require_enabled: bool,
        stop_generation: Option<u64>,
    },
}

pub trait LocalSetupHost {
    fn managed(&self) -> bool;
    fn choose(&mut self, labels: &[String], default: usize) -> Option<usize>;
    fn confirm_download(&mut self, description: &str) -> bool;
    /// Recheck package identity, authorization and generation before changing
    /// the engine. Successful activation also persists the local default.
    fn start_authorized(&mut self, action: Action<'_>) -> Result<String, String>;
    fn view(&mut self, id: &str) -> Result<Value, String>;
    fn pause(&mut self, id: &str) -> bool;
    fn wait_interrupted(&mut self, duration: Duration) -> bool;
    fn print(&mut self, text: &str);
}

fn follow(host: &mut impl LocalSetupHost, action: Action<'_>) -> Result<Value, String> {
    let id = host.start_authorized(action)?;
    if id.is_empty() {
        return Err("Missing setup job ID".into());
    }
    let mut phase = String::new();
    let mut width = 0usize;
    loop {
        let view = host.view(&id)?;
        if field(&view, "status") != "running" {
            if width > 0 {
                host.print("\n");
            }
            return match field(&view, "status") {
                "done" => Ok(view),
                "paused" => Err("Setup paused".into()),
                _ => Err("Local setup failed".into()),
            };
        }
        if field(&view, "phase") != phase {
            if width > 0 {
                host.print("\n");
            }
            phase = field(&view, "phase").into();
            width = 0;
        }
        let line = progress_line(&view);
        let size = line.chars().count();
        host.print(&format!(
            "\r{line}{}",
            " ".repeat(width.saturating_sub(size))
        ));
        width = size;
        if host.wait_interrupted(POLL) {
            host.print("\n");
            if !yes(&host.view(&id)?, "can_pause") || !host.pause(&id) {
                return Err("Stopped following setup".into());
            }
            for _ in 0..75 {
                let state = host.view(&id)?;
                match field(&state, "status") {
                    "running" => {
                        host.wait_interrupted(POLL);
                    }
                    "done" => return Ok(state),
                    "paused" => return Err("Paused. Run amateras model to resume.".into()),
                    _ => return Err("Local setup failed".into()),
                }
            }
            return Err("Pause not confirmed within 15 seconds".into());
        }
    }
}

pub fn model_flow_local(
    host: &mut impl LocalSetupHost,
    hardware: &Value,
    status: &Value,
    catalog: &Value,
) -> Result<Option<String>, String> {
    let installed = status["runtime_installed"]
        .as_bool()
        .ok_or("Unknown engine state")?;
    let tag = field(status, "configured_tag");
    let gpu = field(hardware, "gpu_name");
    host.print(&format!(
        "  Machine:  {}{} {} memory · {} RAM\n",
        if gpu.is_empty() {
            String::new()
        } else {
            format!("{gpu} · ")
        },
        field(hardware, "vram_label"),
        if yes(hardware, "uma") {
            "unified"
        } else {
            "GPU"
        },
        gb(&hardware["ram_total_bytes"])
    ));
    if installed {
        host.print(&format!(
            "  Engine:   llama.cpp {} ({}){}\n",
            field(status, "tag"),
            field(status, "runtime_backend"),
            if yes(status, "update_available") {
                "  (update available)"
            } else {
                ""
            }
        ));
    } else {
        host.print(&format!(
            "  Engine:   not installed. Select a model to install llama.cpp {tag}\n"
        ));
    }
    let rows = catalog["models"].as_array().ok_or("Missing catalog")?;
    let mut options = Vec::new();
    let mut labels = Vec::new();
    for row in rows {
        if !yes(row, "fits")
            || yes(row, "needs_engine")
            || is_known_non_chat_model(field(row, "model_id"))
        {
            continue;
        }
        let downloaded = yes(row, "downloaded");
        let target = if downloaded {
            field(row, "downloaded_model_id")
        } else {
            field(row, "id")
        };
        let current = if downloaded {
            target
        } else {
            field(row, "model_id")
        };
        options.push((
            target,
            current,
            field(row, "display_name"),
            downloaded,
            yes(row, "recommended"),
        ));
        labels.push(format!(
            "{}{} ({}{}) — {}",
            if yes(row, "recommended") {
                "★ "
            } else {
                "  "
            },
            field(row, "display_name"),
            field(row, "size_label"),
            if downloaded { ", downloaded" } else { "" },
            field(row, "fit_summary")
        ));
    }
    if rows.len() != options.len() {
        host.print(&format!(
            "  {} catalog model(s) unavailable.\n",
            rows.len() - options.len()
        ));
    }
    for model in status["models"]
        .as_array()
        .ok_or("Missing local inventory")?
    {
        let id = field(model, "id");
        if id.is_empty()
            || is_known_non_chat_model(id)
            || rows.iter().any(|r| field(r, "downloaded_model_id") == id)
        {
            continue;
        }
        options.push((id, id, id, true, false));
        labels.push(format!("  {id} — {} · on disk", field(model, "size_label")));
    }
    let active = field(status, "active_model_id");
    let default = if let Some(idx) = options
        .iter()
        .rposition(|v| !active.is_empty() && v.1 == active)
    {
        labels[idx].push_str("  ← currently active");
        idx
    } else {
        options.iter().position(|v| v.4).unwrap_or(0)
    };
    labels.push("Leave unchanged".into());
    let Some(idx) = host.choose(&labels, default) else {
        return Ok(None);
    };
    let Some(&(id, _, name, downloaded, _)) = options.get(idx) else {
        return Ok(None);
    };
    if host.managed() || id.trim().is_empty() || is_known_non_chat_model(id) {
        return Err("Local model activation unavailable".into());
    }
    let engine = format!("the llama.cpp engine ({tag})");
    if !downloaded {
        let prefix = if installed {
            String::new()
        } else {
            format!("{engine} and ")
        };
        if !host.confirm_download(&format!("{prefix}{}", labels[idx])) {
            return Ok(None);
        }
        follow(host, Action::Quickstart(id))?;
    } else {
        let generation = if installed {
            None
        } else {
            if !host.confirm_download(&engine) {
                return Ok(None);
            }
            let job = follow(host, Action::InstallRuntime)?;
            Some(
                job["_stop_generation"]
                    .as_u64()
                    .ok_or("Missing stop generation")?,
            )
        };
        follow(
            host,
            Action::Activate {
                model_id: id,
                require_enabled: !installed && yes(status, "enabled"),
                stop_generation: generation,
            },
        )?;
    }
    host.print(&format!(
        "Default model set to: {name} (via Local models · llama.cpp)\n"
    ));
    Ok(Some(name.to_owned()))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Result {
        job_id,
    }
    Row {
        downloaded,
        fit_summary => "",
        recommended,
    }
    Status {
        active_model_id,
        update_available,
    }
}

pub const POLL_S: f64 = 0.2;
pub const PAUSE_WAIT_S: f64 = 15.0;

crate::native::inputs::required! {
    Hw {
        gpu_name,
    }
    Row {
        display_name,
        downloaded_model_id,
        id,
        size_label,
    }
    Running {
        pause,
    }
    Status {
        configured_tag,
        enabled,
        models,
        runtime_backend,
        runtime_installed,
        tag,
    }
    View {
        bytes_per_sec,
        eta_seconds,
        phase,
        status,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Hw {
        gpu_name,
        ram_total_bytes || 0,
        uma,
        vram_label,
    }
    Running {
        pause,
    }
    View {
        bytes_per_sec,
        done_bytes || 0,
        error || "Setup failed",
        eta_seconds,
        percent => 0,
        phase,
        total_bytes,
    }
}

crate::native::inputs::checks! {
    Row {
        has_downloaded ["downloaded"] truthy,
    }
    Running {
        pause_is_null ["pause"] eq => null,
    }
    View {
        eta_seconds_is_not_null ["eta_seconds"] ne => null,
        has_bytes_per_sec ["bytes_per_sec"] truthy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn stale_download_counters_disappear_after_transfer() {
        let mut view = json!({"phase":"downloading","total_bytes":1073741824,"bytes_per_sec":10485760,"eta_seconds":65});
        assert_eq!(
            progress_line(&view),
            "  Starting  0%  0.0 GB / 1.0 GB  10 MB/s  ~1m05s left"
        );
        view["phase"] = json!("activating");
        assert_eq!(progress_line(&view), "  Starting");
    }
}
