//! Model-facing contract only. The host supplies any implementation.
const DEFINITIONS: &str = r####"[
  [
    "code_execution",
    {
      "name": "execute_code",
      "description": "Run code in the host-provided session kernel. Print the result to stdout.",
      "parameters": {
        "type": "object",
        "properties": {
          "code": {
            "type": "string",
            "description": "Python code to execute; print your final result to stdout."
          },
          "reset": {
            "type": "boolean",
            "description": "Discard the kernel's persistent state and start fresh before running this code."
          }
        },
        "required": [
          "code"
        ]
      }
    }
  ]
]"####;

pub(super) static SOURCE: super::schemas::Source = {
    use super::schemas::{Registration, Source};
    Source::new(
        DEFINITIONS,
        &[Registration {
            name: "execute_code",
            icon: "🐍",
            compatibility: &["command"],
            handler_checked: &["code"],
            result_limit: Some(100000),
            asynchronous: false,
        }],
    )
};

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_RPC_DIR", InputType::Text, None),
        Input::new("AMATERAS_RPC_PERSISTENT", InputType::Text, None),
        Input::new("AMATERAS_RPC_SOCKET", InputType::Text, None),
        Input::new("AMATERAS_RPC_TOKEN", InputType::Text, None),
    ]
};

crate::hermes_cli::config::readers! {
    Config {
        env_type,
    }
    Cfg {
        kernel_idle_timeout => 1800,
    }
}

pub fn matches_execution_modes(value: &str) -> bool {
    matches!(value, "project" | "strict")
}

crate::native::inputs::fields! {
    Args {
        code => "",
        reset => false,
    }
    Kwargs {
        conversation_id,
        enabled_tools,
        session_id,
        task_id,
        turn_id,
    }
}

pub const DEFAULT_TIMEOUT: usize = 300;
pub const DEFAULT_MAX_TOOL_CALLS: usize = 50;
pub const MAX_STDOUT_BYTES: usize = 50_000;
pub const MAX_STDERR_BYTES: usize = 10_000;
pub const MAX_SPILLED_STDOUT_BYTES: usize = 5_000_000;

crate::native::inputs::fields! {
    @module runtime_inputs;
    KernelResult {
        error,
        in_flight || {},
        status => "error",
        stderr => "",
        stdout => "",
        tool_calls_made => 0,
        tool_errors,
        traceback => "",
    }
    Overrides {
        cwd,
    }
    ScriptResult {
        output => "",
    }
}

crate::native::inputs::required! {
    Config {
        cwd,
        timeout,
    }
    KernelResult {
        error,
        tool_errors,
    }
    Result {
        duration_seconds,
        output,
        status,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Args {
        code ["code"],
        command ["command"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        env_type,
    }
    PyCheck {
        output => "",
    }
}

crate::native::inputs::assign! {
    Body {
        set_user_summary ["user_summary"],
    }
    EnvMap {
        set_tz ["TZ"],
    }
    Metadata {
        set_stdout_spill_path ["stdout_spill_path"],
        set_warning ["warning"],
    }
    Result {
        set_error ["error"],
        set_kernel ["kernel"],
        set_output ["output"],
        set_status ["status"] => "error",
        set_tool_errors ["tool_errors"],
    }
}

crate::native::inputs::checks! {
    Config {
        env_type_is_not_vercel_sandbox ["env_type"] ne => "vercel_sandbox",
    }
    KernelResult {
        has_tool_errors ["tool_errors"] truthy,
    }
}
