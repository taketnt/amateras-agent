use serde_json::Value;
pub const IF_BUSY_VALUES: [&str; 3] = ["queue", "steer", "interrupt"];
pub fn parse_if_busy(body: &Value) -> Result<Option<&str>, &'static str> {
    if body["if_busy"].is_null() {
        return Ok(None);
    }
    body["if_busy"]
        .as_str()
        .filter(|v| IF_BUSY_VALUES.contains(v))
        .map(Some)
        .ok_or("'if_busy' must be one of: queue, steer, interrupt")
}
fn turn(row: &Value) -> &Value {
    &row["payload"]["api_turn_v1"]
}
fn inputs(row: &Value) -> Value {
    let mut copy = turn(row).clone();
    if let Some(map) = copy.as_object_mut() {
        for k in ["history", "run_owner_scope", "durable_approvals"] {
            map.remove(k);
        }
    }
    copy
}
pub fn steers_losslessly(row: &Value, head: &Value) -> bool {
    row["payload"]
        .as_object()
        .is_some_and(|p| p.len() == 2 && p.contains_key("text") && p.contains_key("api_turn_v1"))
        && turn(row).is_object()
        && turn(row)["history"].is_null()
        && turn(row).get("media").is_none()
        && inputs(row) == inputs(head)
}
#[derive(Debug, PartialEq, Eq)]
pub enum Delivery<'a> {
    Started,
    Queued,
    Steer(&'a Value),
    Interrupt(&'a Value),
}
/// Decisions never directly interrupt or launch a turn. Recheck generation in the authority transaction.
pub fn decide<'a>(mode: &str, row: &Value, rows: &'a [Value]) -> Delivery<'a> {
    let Some(seq) = row["seq"].as_i64() else {
        return Delivery::Queued;
    };
    let Some(session) = row["target_session_id"].as_str().filter(|s| !s.is_empty()) else {
        return Delivery::Queued;
    };
    let mut ahead = rows
        .iter()
        .filter(|r| {
            r["target_session_id"] == session
                && r["seq"].as_i64().is_some_and(|n| n < seq)
                && r["status"] != "terminal"
        })
        .peekable();
    if ahead.peek().is_none() {
        return Delivery::Started;
    }
    let Some(head) = ahead.find(|r| r["status"] == "started") else {
        return Delivery::Queued;
    };
    let scope = &turn(row)["run_owner_scope"];
    if head["principal_id"] != "api"
        || row["principal_id"] != "api"
        || !row["payload"]["text"].is_string()
        || !head["generation"].is_i64()
        || scope.as_str().is_none_or(str::is_empty)
        || &turn(head)["run_owner_scope"] != scope
    {
        return Delivery::Queued;
    }
    match mode {
        "steer" if steers_losslessly(row, head) => Delivery::Steer(head),
        "interrupt" => Delivery::Interrupt(head),
        _ => Delivery::Queued,
    }
}
pub fn row_delivery(row: &Value, head: Option<&Value>) -> &'static str {
    if !row.is_object()
        || row["status"] == "queued"
        || row["status"] == "terminal" && row["outcome"] == "cancelled"
    {
        "queued"
    } else if matches!(row["outcome"].as_str(), Some("steering" | "steered"))
        || row["status"] == "terminal"
            && row["outcome"] == "interrupted"
            && head.is_some_and(|h| h["generation"] == row["generation"])
    {
        "steered"
    } else {
        "started"
    }
}

crate::native::inputs::fields! {
    Body {
        if_busy,
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Row {
        payload || {},
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Current {
        status => "queued",
    }
}

crate::native::inputs::required! {
    Head {
        generation,
        principal_id,
        request_id,
    }
    Row {
        admission_id,
        seq,
        status,
        target_session_id,
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Turn {
        media ["media"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Payload {
        api_turn_v1 || {},
    }
    Turn {
        history,
    }
}

crate::native::inputs::assign! {
    Chosen {
        set_head ["head"],
    }
}

crate::native::inputs::checks! {
    Turn {
        history_is_null ["history"] eq => null,
    }
}
