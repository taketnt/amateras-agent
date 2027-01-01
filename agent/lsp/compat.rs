use serde_json::Value;
use std::{collections::HashSet, fs, path::Path};
pub fn strip_jsonc(input: &str) -> String {
    let mut it = input.trim_start_matches('\u{feff}').chars().peekable();
    let mut quoted = false;
    let mut out = String::new();
    while let Some(c) = it.next() {
        match c {
            '\\' if quoted => {
                out.push(c);
                if let Some(next) = it.next() {
                    out.push(next);
                }
            }
            '"' => {
                quoted = !quoted;
                out.push(c);
            }
            '/' if !quoted && it.peek() == Some(&'/') => {
                for ch in it.by_ref() {
                    if ch == '\n' {
                        out.push(ch);
                        break;
                    }
                }
            }
            '/' if !quoted && it.peek() == Some(&'*') => {
                it.next();
                while let Some(ch) = it.next() {
                    if ch == '*' && it.peek() == Some(&'/') {
                        it.next();
                        break;
                    }
                }
            }
            ']' | '}' if !quoted => {
                out.truncate(out.trim_end().len());
                if out.ends_with(',') {
                    out.pop();
                }
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}
fn removed(options: &Value) -> bool {
    options.as_object().is_some_and(|map| {
        map.iter().any(|(key, v)| {
            let value = v.as_str().unwrap_or_default().to_ascii_lowercase();
            match key.as_str() {
                "baseUrl" | "outFile" | "downlevelIteration" | "ignoreDeprecations" => true,
                "target" => matches!(value.as_str(), "es3" | "es5"),
                "moduleResolution" => matches!(value.as_str(), "node" | "node10" | "classic"),
                "module" => matches!(value.as_str(), "amd" | "umd" | "system" | "none"),
                "esModuleInterop" | "allowSyntheticDefaultImports" | "alwaysStrict" => {
                    v.as_bool() == Some(false)
                }
                _ => false,
            }
        })
    })
}
pub fn tsconfig_needs_typescript6(root: &Path) -> bool {
    let mut pending: Vec<_> = ["tsconfig.json", "jsconfig.json"]
        .iter()
        .map(|n| root.join(n))
        .filter(|p| p.is_file())
        .collect();
    let mut seen = HashSet::new();
    while let Some(path) = pending.pop() {
        let Ok(path) = path.canonicalize() else {
            return true;
        };
        if !seen.insert(path.clone()) {
            continue;
        }
        if seen.len() > 16
            || !path.is_file()
            || path.metadata().map_or(true, |m| m.len() > 4_194_304)
        {
            return true;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            return true;
        };
        let Ok(data) = serde_json::from_str::<Value>(&strip_jsonc(&raw)) else {
            return true;
        };
        if !data.is_object() || removed(&data["compilerOptions"]) {
            return true;
        }
        let dir = path.parent().unwrap_or(root);
        let specs = match &data["extends"] {
            Value::Null => &[][..],
            Value::String(_) => std::slice::from_ref(&data["extends"]),
            Value::Array(a) => a.as_slice(),
            _ => return true,
        };
        for spec in specs {
            let Some(s) = spec.as_str() else { return true };
            let mut p = if s.starts_with(['.', '/']) {
                dir.join(s)
            } else {
                root.join("node_modules").join(s)
            };
            if p.is_dir() {
                p.push("tsconfig.json");
            } else if !s.ends_with(".json") && !p.exists() {
                p.as_mut_os_string().push(".json");
            }
            pending.push(p);
        }
        if !data["references"].is_null() && !data["references"].is_array() {
            return true;
        }
        for s in data["references"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|r| r["path"].as_str())
        {
            let p = dir.join(s);
            pending.push(if p.is_dir() {
                p.join("tsconfig.json")
            } else {
                p
            });
        }
    }
    false
}
pub fn project_configures_pyright(root: &Path) -> bool {
    if root.join("ty.toml").is_file() {
        return false;
    }
    let mut found = root.join("pyrightconfig.json").is_file();
    let path = root.join("pyproject.toml");
    if !path.is_file() {
        return found;
    }
    let Ok(raw) = fs::read_to_string(path) else {
        return true;
    };
    let mut section = String::new();
    for line in raw.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        let key = if line.starts_with('[') {
            if !line.ends_with(']') {
                return true;
            }
            section = line
                .trim_matches(&['[', ']'][..])
                .replace([' ', '"', '\''], "");
            section.clone()
        } else if let Some((name, _)) = line.split_once('=') {
            format!("{}.{}", section, name.replace([' ', '"', '\''], ""))
                .trim_start_matches('.')
                .to_owned()
        } else {
            continue;
        };
        if key == "tool.ty" || key.starts_with("tool.ty.") {
            return false;
        }
        if ["tool.pyright", "tool.basedpyright"]
            .iter()
            .any(|s| key == *s || key.starts_with(&format!("{s}.")))
        {
            found = true;
        }
    }
    found
}

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        compiler_options ["compilerOptions"],
        extends || [],
        references || [],
    }
}

pub const MAX_CONFIGS: usize = 16;

crate::native::inputs::selectors! {
    @module membership;
    Tool {
        basedpyright ["basedpyright"],
        pyright ["pyright"],
        ty ["ty"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Ref {
        path,
    }
}
