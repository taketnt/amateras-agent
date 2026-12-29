//! Terminal handoff for an updater loaded before the checkout changed.
//! Never install dependencies or fall back to pip in that process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    Reload,
    Import,
}

pub type Stop = fn(&str, StopReason) -> !;

pub fn _reload_hermes_constants(stop: Stop) -> ! {
    stop(
        "hermes_cli.managed_uv._reload_hermes_constants",
        StopReason::Reload,
    )
}

pub fn ensure_uv(stop: Stop) -> ! {
    stop("hermes_cli.managed_uv.ensure_uv", StopReason::Import)
}

pub fn update_managed_uv(stop: Stop) -> ! {
    stop(
        "hermes_cli.managed_uv.update_managed_uv",
        StopReason::Import,
    )
}

pub fn resolve_uv(stop: Stop) -> ! {
    stop("hermes_cli.managed_uv.resolve_uv", StopReason::Import)
}

pub fn managed_python_env(stop: Stop) -> ! {
    stop(
        "hermes_cli.managed_uv.managed_python_env",
        StopReason::Import,
    )
}

pub fn rebuild_venv(stop: Stop) -> ! {
    stop("hermes_cli.managed_uv.rebuild_venv", StopReason::Import)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_retired_entries_stop_the_caller() {
        let retired: [fn(Stop) -> !; 5] = [
            ensure_uv,
            update_managed_uv,
            resolve_uv,
            managed_python_env,
            rebuild_venv,
        ];
        for entry in retired {
            let result =
                std::panic::catch_unwind(|| entry(|_, reason| std::panic::panic_any(reason)));
            let error = result.unwrap_err();
            assert_eq!(
                error.downcast_ref::<StopReason>(),
                Some(&StopReason::Import)
            );
        }
    }
}
