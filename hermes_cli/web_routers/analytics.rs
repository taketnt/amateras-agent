use crate::hermes_cli::web_server::{Kind, Param, Route};
pub const ROUTER: &[Route] = &[
    Route::new("GET", "/api/config/raw", "get_config_raw")
        .router("analytics")
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("PUT", "/api/config/raw", "update_config_raw")
        .router("analytics")
        .body("RawConfigUpdate", true)
        .params(&[Param::new("profile", Kind::Str, false)]),
    Route::new("GET", "/api/analytics/usage", "get_usage_analytics")
        .router("analytics")
        .params(&[
            Param::new("days", Kind::Int, false)
                .fallback("30")
                .range(1, 365),
            Param::new("profile", Kind::Str, false),
        ]),
    Route::new("GET", "/api/analytics/models", "get_models_analytics")
        .router("analytics")
        .params(&[
            Param::new("days", Kind::Int, false)
                .fallback("30")
                .range(1, 365),
            Param::new("profile", Kind::Str, false),
        ]),
];

crate::native::inputs::fields! {
    @module runtime_inputs;
    Target {
        last_used_at || 0,
        sessions || 0,
    }
}

crate::native::inputs::required! {
    Aux {
        last_used_at,
    }
    Row {
        model,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Aux {
        last_used_at,
        model || "unknown",
    }
    Row {
        last_used_at || 0,
        model || "",
        sessions || 0,
    }
    Target {
        input_tokens || 0,
        output_tokens || 0,
    }
}

crate::native::inputs::assign! {
    Row {
        set_tool_calls ["tool_calls"] => 0,
    }
    Target {
        set_avg_tokens_per_session ["avg_tokens_per_session"],
        set_last_used_at ["last_used_at"],
        set_sessions ["sessions"],
    }
    Totals {
        set_distinct_models ["distinct_models"],
    }
}

crate::native::inputs::checks! {
    Aux {
        last_used_at_is_not_null ["last_used_at"] ne => null,
    }
}

use crate::hermes_cli::{
    dashboard_auth::base::Source,
    web_deps::{Host, Invocation},
    web_server_profiles::{add_usage, merge_auxiliary, model_name, serving_profile_name, volume},
};
use crate::persistence::sqlite::conversation::usage_analytics::{SQLiteUsageAnalytics, WebUsage};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

fn provider(row: &Value) -> &str {
    row["billing_provider"].as_str().unwrap_or_default()
}
fn key(row: &Value) -> (String, String) {
    (model_name(row).into(), provider(row).into())
}
fn count(row: &Value, k: &str) -> u64 {
    row[k].as_u64().unwrap_or_default()
}
fn latest(row: &mut Value, other: &Value) {
    if other["last_used_at"].as_f64() > row["last_used_at"].as_f64() {
        row["last_used_at"] = other["last_used_at"].clone()
    }
}
fn has_usage(row: &Value) -> bool {
    [
        "input_tokens",
        "output_tokens",
        "cache_read_tokens",
        "reasoning_tokens",
        "estimated_cost",
        "actual_cost",
        "api_calls",
        "tool_calls",
    ]
    .iter()
    .any(|k| row[*k].as_f64().is_some_and(|n| n != 0.))
}

fn cards(mut rows: Vec<Value>, tools: Vec<Value>, aux: Vec<Value>) -> Vec<Value> {
    let mut index = BTreeMap::new();
    let mut first = BTreeMap::new();
    for (pos, row) in rows.iter().enumerate() {
        index.insert(key(row), pos);
        first.entry(model_name(row).to_owned()).or_insert(pos);
    }
    for row in tools {
        if let Some(&pos) = index
            .get(&key(&row))
            .or_else(|| first.get(model_name(&row)))
        {
            rows[pos]["tool_calls"] = count(&rows[pos], "tool_calls")
                .saturating_add(count(&row, "tool_calls"))
                .into();
        }
    }
    for row in aux {
        let pos = *index.entry(key(&row)).or_insert_with(|| {
            rows.push(
                json!({"model":model_name(&row),"billing_provider":provider(&row),
                "sessions":count(&row,"sessions"),"actual_cost":0}),
            );
            rows.len() - 1
        });
        let dst = &mut rows[pos];
        add_usage(dst, &row);
        for k in ["cache_read_tokens", "reasoning_tokens"] {
            dst[k] = count(dst, k).saturating_add(count(&row, k)).into();
        }
        latest(dst, &row);
    }
    // A session with no model call can be attributed only when the model
    // has exactly one provider. Never guess across competing providers.
    let mut targets = BTreeMap::new();
    for (pos, row) in rows.iter().enumerate() {
        if !provider(row).is_empty() {
            targets
                .entry(model_name(row).to_owned())
                .and_modify(|p| *p = None)
                .or_insert(Some(pos));
        }
    }
    for pos in 0..rows.len() {
        if provider(&rows[pos]).is_empty() && !has_usage(&rows[pos]) {
            if let Some(&Some(other)) = targets.get(model_name(&rows[pos])) {
                let src = rows[pos].take();
                rows[other]["sessions"] = count(&rows[other], "sessions")
                    .saturating_add(count(&src, "sessions"))
                    .into();
                latest(&mut rows[other], &src);
            }
        }
    }
    rows.retain(|row| !row.is_null());
    rows.sort_by_key(|r| std::cmp::Reverse(volume(r)));
    rows.into_iter().map(|row|{
        let sessions=count(&row,"sessions");
        let avg=if sessions==0{0.}else{volume(&row) as f64/sessions as f64};
        let mut card=json!({"model":model_name(&row),"provider":provider(&row),"sessions":sessions,
            "avg_tokens_per_session":avg,"capabilities":{},"last_used_at":row["last_used_at"]});
        for k in ["input_tokens","output_tokens","cache_read_tokens","reasoning_tokens","api_calls","tool_calls"]{
            card[k]=count(&row,k).into();
        }
        for k in ["actual_cost","estimated_cost"]{
            card[k]=row[k].as_f64().unwrap_or_default().into();
        }
        card
    }).collect()
}

pub fn report(data: WebUsage, days: u16, models: bool) -> Value {
    let mut totals = data.totals;
    if models {
        let rows = cards(data.routes, data.tools_by_route, data.auxiliary);
        let distinct = rows.iter().map(model_name).collect::<BTreeSet<_>>().len();
        totals["distinct_models"] = distinct.into();
        json!({"models":rows,"totals":totals,"period_days":days})
    } else {
        let (by_model, by_task) = merge_auxiliary(data.by_model, &data.auxiliary);
        json!({"daily":data.daily,"by_model":by_model,"by_task":by_task,
              "totals":totals,"period_days":days,"skills":data.breakdown["skills"],"tools":data.breakdown["tools"]})
    }
}

pub(crate) fn options(call: &Invocation<'_>, profile: &str) -> Result<(u16, bool), u16> {
    let args = call.arguments()?;
    if serving_profile_name(args["profile"].as_str(), profile) != profile {
        return Err(403);
    }
    let days = args["days"]
        .as_u64()
        .filter(|d| (1..=365).contains(d))
        .ok_or(422u16)?;
    let models = match call.request.route.operation {
        "get_models_analytics" => true,
        "get_usage_analytics" => false,
        _ => return Err(404),
    };
    Ok((days as u16, models))
}

/// The caller supplies the connection for the serving profile. A request
/// parameter can never select an arbitrary file or open another profile.
pub struct Analytics<'a> {
    pub db: &'a rusqlite::Connection,
    pub profile: &'a str,
    pub now: f64,
}
impl Host for Analytics<'_> {
    fn authorize(&self, call: &Invocation<'_>) -> bool {
        matches!(
            call.request.route.operation,
            "get_models_analytics" | "get_usage_analytics"
        ) && call.principal.is_some_and(|p| {
            p.valid()
                && matches!(p.source, Source::Session | Source::Bearer | Source::Native)
                && p.profile.as_deref().is_none_or(|s| s == self.profile)
        })
    }
    fn invoke(&self, call: Invocation<'_>) -> Result<Value, u16> {
        if !self.authorize(&call) {
            return Err(403);
        }
        let (days, models) = options(&call, self.profile)?;
        let tx = self.db.unchecked_transaction().map_err(|_| 503u16)?;
        let data = SQLiteUsageAnalytics::new(&tx)
            .web_usage(self.now - f64::from(days) * 86400., models)
            .map_err(|_| 503u16)?;
        tx.commit().map_err(|_| 503u16)?;
        Ok(report(data, days, models))
    }
}
