//! Local model facts. The host supplies only profile-visible registry snapshots.
use super::services::{Service, Services};
use crate::utils::url_safety::http_url_syntax_error;
use serde_json::{json, Value};

type Result<T> = std::result::Result<T, &'static str>;

fn address(url: &str) -> &str {
    let url = url.trim().trim_end_matches('/');
    if url.contains(['?', '#', '@', '\\']) || http_url_syntax_error(url).is_some() {
        ""
    } else {
        url
    }
}

fn key(url: &str, relaxed: bool) -> String {
    let s = address(url);
    let s = if relaxed {
        s.strip_suffix("/v1").unwrap_or(s).trim_end_matches('/')
    } else {
        s
    };
    let Some((scheme, rest)) = s.split_once("://") else {
        return String::new();
    };
    let (host, path) = rest.split_at(rest.find('/').unwrap_or(rest.len()));
    format!("{}://{}{path}", scheme.to_lowercase(), host.to_lowercase())
}

fn total(row: &Value) -> u64 {
    row["total_models"]
        .as_u64()
        .filter(|n| *n > 0)
        .unwrap_or_else(|| row["models"].as_array().map_or(0, |a| a.len() as u64))
}

fn with_model(row: &mut Value, model: &str) {
    let mut listed = row["models"].as_array().cloned().unwrap_or_default();
    if !model.is_empty() && !listed.iter().any(|m| m == model) {
        listed.insert(0, json!(model));
        row["total_models"] = json!(total(row).saturating_add(1));
        row["models"] = Value::Array(listed);
    }
}

fn with_endpoint(rows: &mut Vec<Value>, model: &str, url: &str) -> Result<()> {
    if address(url).is_empty() {
        return Err("invalid public endpoint");
    }
    let known = [false, true].into_iter().find_map(|relaxed| {
        let wanted = key(url, relaxed);
        rows.iter().position(|r| {
            r["is_user_defined"] == true
                && key(r["api_url"].as_str().unwrap_or_default(), relaxed) == wanted
        })
    });
    if let Some(index) = known {
        with_model(&mut rows[index], model);
        let mut i = 0;
        rows.retain(|r| {
            let keep = i == index || r["slug"] != "custom";
            i += 1;
            keep
        });
    } else {
        rows.retain(|r| r["slug"] != "custom");
        let mut row = json!({
            "slug":"custom","name":"Custom endpoint","is_user_defined":true,"api_url":url,
        });
        with_model(&mut row, model);
        rows.insert(0, row);
    }
    Ok(())
}

pub struct HostModels<'a>(pub Services<'a>);

impl HostModels<'_> {
    fn call(&self, op: &str, mut args: Value) -> Result<Value> {
        args["op"] = json!(op);
        self.0.invoke(Service::Models, &args)
    }

    fn rows(&self, provider: &str, model: &str, url: &str) -> Result<Vec<Value>> {
        let snapshot = self.call(
            "picker",
            json!({"current_provider":provider,"current_model":model,"local_only":true}),
        )?;
        let mut rows = snapshot["rows"]
            .as_array()
            .ok_or("invalid model snapshot")?
            .clone();
        let current = if provider.is_empty() {
            snapshot["provider"].as_str().unwrap_or_default()
        } else {
            provider
        };
        if current.trim().eq_ignore_ascii_case("custom") {
            if url.trim().is_empty() {
                for row in rows.iter_mut().filter(|r| r["slug"] == "custom") {
                    with_model(row, model);
                }
            } else {
                with_endpoint(&mut rows, model, url)?;
            }
        }
        Ok(rows)
    }

    pub fn providers(&self, provider: &str, model: &str, url: &str) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        for row in self.rows(provider, model, url)? {
            let Some(slug) = row["slug"].as_str().filter(|s| !s.is_empty()) else {
                continue;
            };
            let custom = row["is_user_defined"] == true;
            let name = row["name"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or(slug);
            let endpoint = address(row["api_url"].as_str().unwrap_or_default());
            let oauth = row["auth_type"]
                .as_str()
                .is_some_and(|s| s.starts_with("oauth"));
            out.push(json!({
                "slug":slug,"name":name,"is_user_defined":custom,
                "api_url":if custom { endpoint } else { "" },
                "is_oauth":!custom && oauth,"total_models":total(&row),
            }));
        }
        Ok(out)
    }

    pub fn models(&self, provider: &str, model: &str, url: &str) -> Result<Vec<String>> {
        let current = if model.is_empty() && url.is_empty() {
            ""
        } else {
            provider
        };
        for row in self.rows(current, model, url)? {
            if row["slug"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case(provider.trim()))
                && row["models"].is_array()
            {
                return serde_json::from_value(row["models"].clone()).map_err(|_| "invalid models");
            }
        }
        Ok(Vec::new())
    }

    pub fn efforts(&self, provider: &str, model: &str) -> Result<Vec<String>> {
        let v = self.call("efforts", json!({"provider":provider,"model":model}))?;
        let mut list: Vec<String> = serde_json::from_value(v).map_err(|_| "invalid efforts")?;
        list.retain(|s| s != "none");
        Ok(list)
    }

    pub fn known(&self, provider: &str) -> Result<bool> {
        self.call("known", json!({"provider":provider}))?
            .as_bool()
            .ok_or("invalid provider lookup")
    }

    pub fn normalize_provider(&self, name: &str) -> Result<String> {
        self.0.ensure_active()?;
        let raw = name.trim().to_lowercase();
        if raw.is_empty() {
            return Ok(raw);
        }
        self.call(
            "normalize_provider",
            json!({"name":raw,"resolve_credentials":false}),
        )?
        .as_str()
        .map(String::from)
        .ok_or("invalid provider name")
    }

    pub fn service_tier(
        &self,
        provider: &str,
        model: &str,
        tier: &str,
        url: Option<&str>,
    ) -> Result<Option<String>> {
        if matches!(tier, "auto" | "cold")
            || url.is_some_and(|u| !u.is_empty() && address(u).is_empty())
        {
            return Err("invalid tier or endpoint");
        }
        let args = json!({"provider":provider,"model":model,"tier":tier,"base_url":url});
        serde_json::from_value(self.call("service_tier", args)?).map_err(|_| "invalid tier")
    }

    pub fn route(&self) -> Result<Value> {
        let row = self.call("route", json!({"local_only":true}))?;
        let url = if row["api_mode"] == "codex_app_server" {
            ""
        } else {
            address(row["base_url"].as_str().unwrap_or_default())
        };
        Ok(json!({"provider":row["provider"],"model":row["model"],"base_url":url}))
    }
}

crate::hermes_cli::config::readers! {
    Config {
        model,
        providers,
    }
}

crate::native::inputs::fields! {
    Payload {
        base_url,
        model,
        provider || "",
        response_model,
        usage,
    }
    Usage {
        cache_write_by_ttl,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        api_url,
        is_user_defined,
        models,
        name,
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Section {
        base_url,
        default_field ["default"],
        model,
        provider,
    }
}

crate::native::inputs::required! {
    Named {
        base_url,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    Payload {
        response_model_or_model ["response_model", "model"],
    }
    Section {
        default_or_model ["default", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Config {
        model,
        providers,
    }
    Main {
        base_url || "",
        provider || "",
    }
}

crate::native::inputs::assign! {
    Cost {
        set_breakdown ["breakdown"],
    }
}

crate::native::inputs::checks! {
    Row {
        is_user_defined_is_true ["is_user_defined"] eq => true,
        slug_is_custom ["slug"] eq => "custom",
        slug_is_not_custom ["slug"] ne => "custom",
    }
}

crate::native::inputs::normalized! {
    Main {
        provider_strip_lower ["provider"] trim_lower true true => "",
    }
    Row {
        slug_lower ["slug"] lower true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_endpoint_wins_before_relaxed_match() {
        let mut rows = vec![
            json!({"slug":"custom"}),
            json!({"slug":"a","is_user_defined":true,"api_url":"https://example.org"}),
            json!({"slug":"b","is_user_defined":true,"api_url":"https://example.org/v1"}),
        ];
        for _ in 0..2 {
            with_endpoint(&mut rows, "new", "https://example.org/v1/").unwrap();
        }
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1]["models"], json!(["new"]));
        assert_eq!(rows[1]["total_models"], 1);
        assert_eq!(address("https://u:p@example.org"), "");
        assert_eq!(address("https://example.org?key=1"), "");
    }
}
