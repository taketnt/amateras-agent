//! Model-facing contract only. The host supplies any implementation.
pub(super) const DEFINITIONS: &str = r####"[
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

pub(crate) const ENV_INPUTS: &[crate::hermes_cli::env_loader::Input] = {
    use crate::hermes_cli::env_loader::{Input, InputType};
    &[
        Input::new("AMATERAS_RPC_DIR", InputType::Text, None),
        Input::new("AMATERAS_RPC_PERSISTENT", InputType::Text, None),
        Input::new("AMATERAS_RPC_SOCKET", InputType::Text, None),
        Input::new("AMATERAS_RPC_TOKEN", InputType::Text, None),
    ]
};
