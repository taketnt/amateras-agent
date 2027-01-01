//! Azure Foundry selection from locally approved deployment metadata.
use super::{
    model_setup::SetupHost,
    model_setup_flows_common::{field, finish_model, pick_model_or_prompt},
};
use crate::{agent::auxiliary_custom_credentials::valid_endpoint, providers::base::hostname};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AzureAuth {
    #[default]
    ApiKey,
    EntraId,
}

#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct AzureCurrent {
    pub base_url: String,
    pub api_mode: String,
    pub auth: AzureAuth,
    pub scope: String,
}

fn azure_endpoint(url: &str) -> bool {
    url.starts_with("https://")
        && valid_endpoint(url)
        && hostname(url).is_some_and(|host| {
            [
                ".openai.azure.com",
                ".services.ai.azure.com",
                ".cognitiveservices.azure.com",
                ".openai.azure.us",
                ".cognitiveservices.azure.us",
                ".openai.azure.cn",
                ".cognitiveservices.azure.cn",
                ".models.ai.azure.com",
            ]
            .iter()
            .any(|suffix| host.ends_with(*suffix))
        })
}

pub fn azure_current(config: &Value) -> AzureCurrent {
    let model = &config["model"];
    if field(model, "provider") != "azure-foundry" {
        return AzureCurrent::default();
    }
    let url = field(model, "base_url");
    let scope = field(&model["entra"], "scope");
    AzureCurrent {
        base_url: if azure_endpoint(url) {
            url.into()
        } else {
            String::new()
        },
        auth: if field(model, "auth_mode").eq_ignore_ascii_case("entra_id") {
            AzureAuth::EntraId
        } else {
            AzureAuth::ApiKey
        },
        api_mode: field(model, "api_mode").into(),
        scope: if valid_scope(scope) {
            scope.into()
        } else {
            String::new()
        },
    }
}

fn valid_scope(scope: &str) -> bool {
    scope.is_empty()
        || (scope.ends_with("/.default")
            && scope.starts_with("https://")
            && valid_endpoint(scope)
            && hostname(scope).is_some_and(|name| {
                name.ends_with(".azure.com")
                    || name.ends_with(".azure.us")
                    || name.ends_with(".azure.cn")
            }))
}

pub fn azure_mode_label(mode: &str) -> &'static str {
    if mode == "chat_completions" {
        "OpenAI-style"
    } else {
        "Anthropic-style"
    }
}

pub fn azure_pick_model(models: &[String], current: &str, answer: Option<&str>) -> Option<String> {
    let input = answer?.trim();
    if models.is_empty() {
        return pick_model_or_prompt(&[], input, current);
    }
    let default = if current.is_empty() {
        models[0].as_str()
    } else {
        current
    };
    pick_model_or_prompt(&models[..models.len().min(30)], input, default)
}

pub fn azure_detect_transport(
    detected: &str,
    current: &str,
    choice: Option<&str>,
) -> Option<&'static str> {
    let selected = if detected.is_empty() {
        choice?.trim()
    } else {
        detected
    };
    match selected {
        "1" | "chat_completions" => Some("chat_completions"),
        "2" | "anthropic_messages" => Some("anthropic_messages"),
        "" if current == "anthropic_messages" => Some("anthropic_messages"),
        "" => Some("chat_completions"),
        _ => None,
    }
}

/// An explicit selection contains no API key, token, tenant or client secret.
pub struct AzureSelection<'a> {
    pub endpoint: &'a str,
    pub deployment: &'a str,
    pub transport: &'a str,
    pub auth: AzureAuth,
    pub scope: &'a str,
    pub credentials_ready: bool,
    pub save_entra_unverified: bool,
    pub context_length: Option<u64>,
}

pub fn model_flow_azure_foundry(
    host: &mut impl SetupHost,
    choice: &AzureSelection<'_>,
) -> Result<Value, String> {
    let url = choice.endpoint.trim().trim_end_matches('/');
    if !azure_endpoint(url) {
        return Err("Expected an Azure Foundry HTTPS endpoint".into());
    }
    let mode =
        azure_detect_transport(choice.transport, "", None).ok_or("Missing Azure transport")?;
    let entra = choice.auth == AzureAuth::EntraId;
    if !(choice.credentials_ready || (entra && choice.save_entra_unverified)) {
        return Err("Local authentication is not ready".into());
    }
    let scope = choice.scope.trim();
    if entra && !valid_scope(scope) {
        return Err("Invalid Entra scope".into());
    }
    finish_model(
        host,
        choice.deployment,
        "azure-foundry",
        Some(url),
        Some(mode),
        |cfg| {
            let model = &mut cfg["model"];
            model["auth_mode"] = if entra { "entra_id" } else { "api_key" }.into();
            if entra && !scope.is_empty() {
                model["entra"] = json!({"scope":scope});
            }
            if let Some(tokens) = choice.context_length.filter(|n| *n > 0) {
                model["context_length"] = tokens.into();
            }
            Ok(())
        },
    )
}

crate::hermes_cli::config::readers! {
    Config {
        model => {},
    }
    ModelCfg {
        provider,
        base_url => "",
        api_mode => "",
        auth_mode,
        entra,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Info {
        env_sources || [],
        hint,
        ok,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    ModelCfg {
        entra || {},
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        model => {},
    }
    CurrentEntra {
        scope || "",
    }
    ModelCfg {
        api_mode => "",
        base_url => "",
        provider,
    }
}

crate::native::inputs::edits! {
    Model {
        pop_entra remove ["entra"] => null,
    }
}

crate::native::inputs::assign! {
    Config {
        set_model ["model"],
    }
    EntraOverrides {
        set_scope ["scope"],
    }
    Model {
        set_api_mode ["api_mode"],
        set_base_url ["base_url"],
        set_context_length ["context_length"],
        set_default ["default"],
        set_entra ["entra"],
        set_provider ["provider"] => "azure-foundry",
    }
}

crate::native::inputs::checks! {
    Info {
        has_ok ["ok"] truthy,
    }
    ModelCfg {
        provider_is_azure_foundry ["provider"] eq => "azure-foundry",
    }
}

crate::native::inputs::normalized! {
    CurrentEntra {
        scope_strip ["scope"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::super::model_setup_flows_common::tests::Host;
    use super::*;

    #[test]
    fn azure_selection_keeps_scope_only() {
        let mut host = Host(json!({"model":{"provider":"custom","api_key":"old"}}), 0);
        let mut choice = AzureSelection {
            endpoint: "https://demo.openai.azure.com/openai/v1",
            deployment: "m",
            transport: "chat_completions",
            auth: AzureAuth::EntraId,
            scope: "https://ai.azure.com/.default",
            credentials_ready: false,
            save_entra_unverified: false,
            context_length: Some(32000),
        };
        assert!(model_flow_azure_foundry(&mut host, &choice).is_err());
        choice.save_entra_unverified = true;
        let saved = model_flow_azure_foundry(&mut host, &choice).unwrap();
        assert_eq!(saved["entra"], json!({"scope":choice.scope}));
        assert!(saved.get("api_key").is_none());
        assert_eq!(host.1, 1);
    }

    #[test]
    fn picker_caps_numbered_results() {
        let rows: Vec<_> = (1..=31).map(|n| format!("m{n}")).collect();
        assert_eq!(
            azure_pick_model(&rows, "", Some("30")).as_deref(),
            Some("m30")
        );
        assert_eq!(
            azure_pick_model(&rows, "", Some("31")).as_deref(),
            Some("31")
        );
        assert!(azure_pick_model(&rows, "m", None).is_none());
    }
}
