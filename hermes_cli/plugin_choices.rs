//! A lexical binding keeps a choice prompt local to the dispatching surface.
use serde_json::{json, Value};

pub type Asker<'a> = dyn FnMut(&str, &[String]) -> Option<String> + 'a;

pub fn bind_asker<T>(asker: &mut Asker<'_>, handler: impl FnOnce(&mut Asker<'_>) -> T) -> T {
    handler(asker)
}

pub fn asker_bound(asker: Option<&Asker<'_>>) -> bool {
    asker.is_some()
}

pub fn clarify_asker(
    mut callback: impl FnMut(Value) -> Value,
) -> impl FnMut(&str, &[String]) -> Option<String> {
    move |question, labels| {
        let reply = callback(json!([{
            "qid":"q0","question":question,"choices":labels,"multi_select":false,
        }]));
        reply["answers"]["q0"].as_str().map(String::from)
    }
}

fn field(v: &Value) -> String {
    v.as_str()
        .map(String::from)
        .unwrap_or_else(|| v.to_string())
}

fn option(choice: &Value) -> Option<(String, String, String)> {
    if let Some(s) = choice.as_str() {
        return Some((s.to_owned(), s.to_owned(), s.to_owned()));
    }
    let value = field(choice.get("value")?);
    let label = choice["label"]
        .as_str()
        .filter(|s| !s.is_empty())
        .unwrap_or(&value)
        .to_owned();
    let description = choice["description"].as_str().unwrap_or_default().trim();
    let shown = if description.is_empty() {
        label.clone()
    } else {
        format!("{label} — {description}")
    };
    Some((value, label, shown))
}

fn fold(s: &str) -> String {
    s.to_lowercase().replace('ß', "ss").replace('ς', "σ")
}

pub fn ask_choice(
    question: &str,
    choices: &[Value],
    asker: Option<&mut Asker<'_>>,
    on_event_loop: bool,
) -> Option<String> {
    if on_event_loop || choices.is_empty() {
        return None;
    }
    let options = choices.iter().map(option).collect::<Option<Vec<_>>>()?;
    let labels: Vec<_> = options.iter().map(|(_, _, s)| s.clone()).collect();
    let answer = (asker?)(question, &labels)?;
    let typed = fold(answer.trim());
    if typed.is_empty() {
        return None;
    }
    options.into_iter().find_map(|(value, label, shown)| {
        (typed == fold(&shown) || typed == fold(&label) || typed == fold(&value)).then_some(value)
    })
}

crate::native::inputs::fields! {
    @module result_inputs;
    Choice {
        description || "",
        label,
    }
}

crate::native::inputs::required! {
    Choice {
        value,
    }
}

crate::native::inputs::normalized! {
    Choice {
        description_strip ["description"] trim true true => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_selection_and_loop_guard() {
        let mut ask = clarify_asker(|v| {
            assert_eq!(v[0]["multi_select"], false);
            assert_eq!(v[0]["choices"][0], "Go — forward");
            json!({"answers":{"q0":" GO "}})
        });
        let choices = [json!({"value":"yes","label":"Go","description":" forward "})];
        let answer = bind_asker(&mut ask, |a| ask_choice("?", &choices, Some(a), false));
        assert_eq!(answer.as_deref(), Some("yes"));
        let mut unexpected = clarify_asker(|_| panic!("blocked event loop"));
        assert_eq!(ask_choice("?", &choices, Some(&mut unexpected), true), None);
        assert_eq!(ask_choice("?", &choices, None, false), None);
    }
}
