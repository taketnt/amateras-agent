//! Google Chat's Markdown subset and Cards v2 wire values.
use serde_json::{json, Value};

fn protect(
    mut text: &str,
    open: &str,
    close: &str,
    mut render: impl FnMut(&str) -> Option<String>,
    saved: &mut Vec<String>,
) -> String {
    let mut out = String::new();
    while let Some(i) = text.find(open) {
        out.push_str(&text[..i]);
        text = &text[i + open.len()..];
        let Some(j) = text.find(close) else {
            out.push_str(open);
            break;
        };
        if let Some(s) = render(&text[..j]) {
            out.push_str(&format!("\0GC{}\0", saved.len()));
            saved.push(s);
            text = &text[j + close.len()..];
        } else {
            out.push_str(open);
        }
    }
    out + text
}
pub fn format_message(content: &str) -> String {
    let mut saved = Vec::new();
    let ticks = "\x60\x60\x60";
    let mut s = protect(
        &content.replace('\0', ""),
        ticks,
        ticks,
        |v| Some(format!("{ticks}{v}{ticks}")),
        &mut saved,
    );
    s = protect(
        &s,
        "\x60",
        "\x60",
        |v| (!v.is_empty()).then(|| format!("\x60{v}\x60")),
        &mut saved,
    );
    s = s
        .split('\n')
        .map(|line| {
            let n = line.bytes().take_while(|&c| c == b'#').count();
            if (1..=6).contains(&n)
                && line[n..].starts_with(char::is_whitespace)
                && !line[n..].trim().is_empty()
            {
                let key = format!("\0GC{}\0", saved.len());
                saved.push(format!("*{}*", line[n..].trim()));
                key
            } else {
                line.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("\n");
    for (tag, repl) in [("***", "*_"), ("**", "*")] {
        s = protect(
            &s,
            tag,
            tag,
            |v| {
                (!v.is_empty() && !v.contains('\n'))
                    .then(|| format!("{repl}{v}{}", if tag == "***" { "_*" } else { "*" }))
            },
            &mut saved,
        );
    }
    s = protect(
        &s,
        "[",
        ")",
        |v| {
            let (label, url) = v.split_once("](")?;
            (!label.is_empty() && !url.is_empty() && !label.contains(']'))
                .then(|| format!("<{url}|{label}>"))
        },
        &mut saved,
    );
    let mut out = String::new();
    for c in s.chars() {
        if !(matches!(c,'\u{200b}'..='\u{200f}'|'\u{2060}'|'\u{feff}'|'\u{fe00}'..='\u{fe0f}'|'\u{e0100}'..='\u{e01ef}')
            || c == ' ' && out.ends_with(' '))
        {
            out.push(c);
        }
    }
    for (i, v) in saved.iter().enumerate().rev() {
        out = out.replace(&format!("\0GC{i}\0"), v);
    }
    out
}
fn string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        Value::Bool(b) => {
            if *b {
                "True".into()
            } else {
                "False".into()
            }
        }
        _ => v.to_string(),
    }
}
fn field(v: &Value, key: &str, fallback: &str) -> String {
    match &v[key] {
        Value::Null | Value::Bool(false) => fallback.into(),
        Value::String(s) if s.is_empty() => fallback.into(),
        x => string(x),
    }
}
fn required(v: &Value, key: &str, section: &str) -> Result<String, String> {
    let s = if v[key].is_null() {
        String::new()
    } else {
        string(&v[key]).trim().to_owned()
    };
    if s.is_empty() {
        Err(format!("{section}.{key} is required"))
    } else {
        Ok(s)
    }
}
fn optional(dst: &mut Value, src: &Value, fields: &[(&str, &str)]) {
    for &(k, out) in fields {
        let s = field(src, k, "");
        if !s.is_empty() {
            dst[out] = s.into();
        }
    }
}
fn list(
    v: &Value,
    key: &str,
    err: &str,
    f: fn(&Value) -> Result<Value, String>,
) -> Result<Vec<Value>, String> {
    v[key]
        .as_array()
        .filter(|a| !a.is_empty())
        .ok_or(err)?
        .iter()
        .map(f)
        .collect()
}
fn button(v: &Value) -> Result<Value, String> {
    let text = required(v, "text", "button")?;
    let action = required(v, "action", "button")?;
    let mut params = Vec::new();
    if !v["parameters"].is_null() {
        let map = v["parameters"]
            .as_object()
            .ok_or("button.parameters must be an object")?;
        let mut keys = map.keys().collect::<Vec<_>>();
        keys.sort_unstable();
        for k in keys {
            params.push(json!({"key":k,"value":string(&map[k])}));
        }
    }
    Ok(json!({"text":text,"onClick":{"action":{"function":action,"parameters":params}}}))
}
fn item(v: &Value) -> Result<Value, String> {
    if !v.is_object() {
        return Err("selection items must be objects".into());
    }
    Ok(
        json!({"text":required(v,"text","selection item")?,"value":required(v,"value","selection item")?,"selected":v["selected"].as_bool().unwrap_or(false)}),
    )
}
fn widget(v: &Value) -> Result<Value, String> {
    if !v.is_object() {
        return Err("card widgets must be objects".into());
    }
    let req = |key: &str| required(v, key, "widget");
    Ok(match field(v, "type", "<missing>").trim() {
        "text" | "text_paragraph" => {
            json!({"textParagraph":{"text":format_message(&req("text")?)}})
        }
        "decorated_text" => {
            let mut d = json!({"text":format_message(&req("text")?),"wrapText":v["wrap_text"].as_bool().unwrap_or(true)});
            optional(
                &mut d,
                v,
                &[("top_label", "topLabel"), ("bottom_label", "bottomLabel")],
            );
            json!({"decoratedText":d})
        }
        "buttons" | "button_list" => {
            json!({"buttonList":{"buttons":list(v,"buttons","button widgets require at least one button",button)?}})
        }
        "selection" | "selection_input" => {
            let name = req("name")?;
            json!({"selectionInput":{"name":name,"label":field(v,"label",&name),"type":field(v,"selection_type","CHECK_BOX"),
                "items":list(v,"items","selection widgets require at least one item",item)?}})
        }
        "image" => {
            let mut img = json!({"imageUrl":req("image_url")?});
            optional(&mut img, v, &[("alt_text", "altText")]);
            json!({"image":img})
        }
        "divider" => json!({"divider":{}}),
        other => return Err(format!("unsupported widget type: {other}")),
    })
}
fn section(v: &Value) -> Result<Value, String> {
    if !v.is_object() {
        return Err("card sections must be objects".into());
    }
    let mut s = json!({"widgets":list(v,"widgets","card section widgets must contain at least one widget",widget)?});
    optional(&mut s, v, &[("header", "header")]);
    Ok(s)
}
pub fn card_spec_to_cards_v2(spec: &Value) -> Result<Value, String> {
    if !spec.is_object() {
        return Err("card must be an object".into());
    }
    let mut card = json!({"sections":list(spec,"sections","card.sections must contain at least one section",section)?});
    let h = &spec["header"];
    if !h.is_null() && h != &json!({}) {
        if !h.is_object() {
            return Err("card.header must be an object".into());
        }
        let mut header = json!({"title":required(h,"title","card.header")?});
        optional(
            &mut header,
            h,
            &[
                ("subtitle", "subtitle"),
                ("image_url", "imageUrl"),
                ("image_alt_text", "imageAltText"),
            ],
        );
        if !header["imageUrl"].is_null() {
            header["imageType"] = field(h, "image_type", "SQUARE").into();
        }
        card["header"] = header;
    }
    Ok(json!({"cardId":field(spec,"card_id","amateras-card"),"card":card}))
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        selected => false,
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Button {
        parameters || {},
    }
    Widget {
        type_field ["type"] || "",
    }
}

crate::native::inputs::assign! {
    Rendered {
        set_image_type ["imageType"],
        set_image_url ["imageUrl"],
    }
}

crate::native::inputs::normalized! {
    Widget {
        type_field_strip ["type"] trim true true => "",
    }
}
