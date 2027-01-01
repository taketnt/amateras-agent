use crate::tools::schema_sanitizer::resolve_local_schema_ref;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq)]
pub struct FileInput {
    pub pointer: String,
    pub kind: &'static str,
    pub mode: &'static str,
    pub value: Value,
    pub constraints: Value,
}
pub fn walk_file_inputs(schema: &Value, arguments: &Value) -> Result<Vec<FileInput>, &'static str> {
    struct Walk<'a> {
        root: &'a Value,
        remaining: usize,
        seen: BTreeMap<String, usize>,
        entries: Vec<FileInput>,
    }
    impl Walk<'_> {
        fn visit(
            &mut self,
            node: &Value,
            v: &Value,
            path: &str,
            depth: usize,
        ) -> Result<(), &'static str> {
            if !node.is_object() || v.is_null() {
                return Ok(());
            }
            if depth > 64 || self.remaining == 0 {
                return Err("File schema exceeds traversal limits");
            }
            self.remaining -= 1;
            let resolved;
            let n = if node.get("$ref").is_some() {
                resolved = resolve_local_schema_ref(node, self.root);
                if resolved.get("$ref").is_some() {
                    return Err("Unresolved file schema reference");
                }
                &resolved
            } else {
                node
            };
            for (flag, kind) in [
                ("file_uploadable", "upload"),
                ("file_download_target", "download"),
            ] {
                if n[flag] == "directory" || (n[flag] == true && !v.is_array()) {
                    let entry = FileInput {
                        pointer: path.into(),
                        kind,
                        mode: if n[flag] == "directory" {
                            "directory"
                        } else {
                            "file"
                        },
                        value: v.clone(),
                        constraints: if n["file_constraints"].is_object() {
                            n["file_constraints"].clone()
                        } else {
                            json!({})
                        },
                    };
                    if path.is_empty() {
                        return Err("Ambiguous file input");
                    }
                    if let Some(&i) = self.seen.get(path) {
                        if self.entries[i] != entry {
                            return Err("Ambiguous file input");
                        }
                    } else {
                        self.seen.insert(path.into(), self.entries.len());
                        self.entries.push(entry);
                    }
                    return Ok(());
                }
            }
            for branch in ["allOf", "anyOf", "oneOf"] {
                for opt in n[branch].as_array().into_iter().flatten() {
                    self.visit(opt, v, path, depth + 1)?;
                }
            }
            if let Some(obj) = v.as_object() {
                for (k, val) in obj {
                    let child = n["properties"].get(k).unwrap_or(&n["additionalProperties"]);
                    self.visit(
                        child,
                        val,
                        &format!("{path}/{}", k.replace('~', "~0").replace('/', "~1")),
                        depth + 1,
                    )?;
                }
            }
            if let Some(a) = v.as_array() {
                for (i, val) in a.iter().enumerate() {
                    self.visit(
                        n["prefixItems"].get(i).unwrap_or(&n["items"]),
                        val,
                        &format!("{path}/{i}"),
                        depth + 1,
                    )?;
                }
            }
            Ok(())
        }
    }
    let mut w = Walk {
        root: schema,
        remaining: 100_000,
        seen: BTreeMap::new(),
        entries: vec![],
    };
    w.visit(schema, arguments, "", 0)?;
    Ok(w.entries)
}
pub fn model_schema(n: &Value) -> Value {
    match n {
        Value::Array(a) => Value::Array(a.iter().map(model_schema).collect()),
        Value::Object(_) if n["file_uploadable"] == true || n["file_uploadable"] == "directory" => {
            let noun = if n["file_uploadable"] == "directory" {
                "directory"
            } else {
                "file"
            };
            json!({"type":"string","description":format!("{} Pass a local {noun} path.",n["description"].as_str().unwrap_or("")).trim()})
        }
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| (k.clone(), model_schema(v)))
                .collect(),
        ),
        _ => n.clone(),
    }
}
crate::native::inputs::fields! {
    @module result_inputs;
    Node {
        additional_properties ["additionalProperties"],
        description || "",
        file_constraints || {},
        file_uploadable,
        items,
        prefix_items ["prefixItems"],
        properties || {},
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_and_ambiguous() {
        let a = json!({"a/b~":["x"]});
        let s = json!({"additionalProperties":{"items":{"file_uploadable":true}}});
        assert_eq!(walk_file_inputs(&s, &a).unwrap()[0].pointer, "/a~1b~0/0");
        assert!(walk_file_inputs(
            &json!({"oneOf":[s,{"additionalProperties":{"items":{"file_download_target":true}}}]}),
            &a
        )
        .is_err());
    }
}
