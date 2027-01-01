use serde_json::{json, Value};
use std::{collections::BTreeMap, path::PathBuf};

fn size(text: &str) -> Value {
    json!({"chars":text.chars().count(),"bytes":text.len()})
}

// Match the spaces after commas and colons in the upstream JSON report.
fn json_bytes(v: &Value) -> usize {
    match v {
        Value::Array(a) => {
            2 + 2 * a.len().saturating_sub(1) + a.iter().map(json_bytes).sum::<usize>()
        }
        Value::Object(m) => {
            2 + 2 * m.len().saturating_sub(1)
                + m.iter()
                    .map(|(k, v)| serde_json::to_string(k).unwrap().len() + 2 + json_bytes(v))
                    .sum::<usize>()
        }
        _ => v.to_string().len(),
    }
}

fn skill_block(text: &str) -> Option<&str> {
    let tail = &text[text.find("<available_skills>")?..];
    let close = "</available_skills>";
    Some(&tail[..tail.find(close)? + close.len()])
}

pub fn skills_breakdown(block: &str, paths: &BTreeMap<String, PathBuf>) -> Vec<Value> {
    let mut rows = vec![];
    for line in block.lines() {
        let compact = line
            .strip_prefix("  ")
            .and_then(|s| s.rsplit_once(" [names only]: "))
            .filter(|(group, _)| !group.is_empty());
        let names: Vec<_> = if let Some((_, csv)) = compact {
            csv.split(',')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .collect()
        } else if let Some(item) = line.trim_start().strip_prefix("- ") {
            let name = item.split(": ").next().unwrap_or_default().trim();
            if name.is_empty() {
                continue;
            }
            vec![name]
        } else {
            continue;
        };
        let extra = line.len() - names.iter().map(|s| s.len()).sum::<usize>();
        let count = names.len();
        for (i, name) in names.into_iter().enumerate() {
            let shared = extra / count + usize::from(i < extra % count);
            let path = paths.get(name);
            let bytes = path.and_then(|p| p.metadata().ok()).map(|m| m.len());
            rows.push(json!({"name":name,"index_line_bytes":name.len()+shared,
                "index_line_total_bytes":line.len(),"index_line_skill_count":count,
                "index_line_shared_bytes":if compact.is_some() {shared} else {0},
                "skill_md_bytes":bytes,"path":path.map(|p| p.to_string_lossy()).unwrap_or_default()}));
        }
    }
    rows.sort_by_key(|r| {
        (
            std::cmp::Reverse(r["skill_md_bytes"].as_u64().unwrap_or(0)),
            r["name"].as_str().unwrap_or_default().to_owned(),
        )
    });
    rows
}

pub struct Inspection<'a> {
    pub platform: &'a str,
    pub model: &'a str,
    pub full: &'a str,
    pub stable: &'a str,
    pub context: &'a str,
    pub volatile: &'a str,
    pub memory: &'a str,
    pub user_profile: &'a str,
    pub tools: &'a [Value],
}

pub fn compute_prompt_breakdown(
    p: &Inspection<'_>,
    paths: &BTreeMap<String, PathBuf>,
    toolsets: &BTreeMap<String, String>,
) -> Value {
    let block = skill_block(p.volatile)
        .or_else(|| skill_block(p.stable))
        .unwrap_or_default();
    let mut groups = BTreeMap::new();
    let mut total = 2 + 2 * p.tools.len().saturating_sub(1);
    for tool in p.tools {
        let name = tool["function"]["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .or_else(|| tool["name"].as_str())
            .unwrap_or_default();
        let group = toolsets
            .get(name)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("(unknown)");
        let row = groups.entry(group).or_insert((0usize, 0usize));
        let bytes = json_bytes(tool);
        row.0 += 1;
        row.1 += bytes;
        total += bytes;
    }
    let mut stats: Vec<_> = groups.into_iter().collect();
    stats.sort_by_key(|(_, (_, bytes))| std::cmp::Reverse(*bytes));
    let by_group: Vec<_> = stats.into_iter().map(|(group, (count, bytes))|
        json!({"toolset":group,"tool_count":count,"json_bytes":bytes})).collect();
    let parts = [
        ("stable (identity/guidance/skills)", p.stable),
        ("context (AGENTS.md/cwd files)", p.context),
        ("volatile (memory/profile/timestamp)", p.volatile),
    ]
    .map(|(name, s)| (name, s.chars().count(), s.len()));
    json!({"platform":p.platform,"model":p.model,"system_prompt":size(p.full),
        "skills_index":size(block),"memory":size(p.memory),"user_profile":size(p.user_profile),
        "tools":{"count":p.tools.len(),"json_bytes":total},"sections":parts,
        "skills_breakdown":skills_breakdown(block,paths),"toolsets_breakdown":by_group})
}

#[test]
fn shared_index_bytes_sum_to_utf8_row() {
    let line = "  local [names only]: 一, two";
    let rows = skills_breakdown(line, &BTreeMap::new());
    assert_eq!(rows.len(), 2);
    assert_eq!(
        rows.iter()
            .map(|r| r["index_line_bytes"].as_u64().unwrap())
            .sum::<u64>(),
        line.len() as u64
    );
    assert_eq!(json_bytes(&json!({"a":[1,2]})), r#"{"a": [1, 2]}"#.len());
}

crate::hermes_cli::config::readers! {
    Cfg {
        agent,
    }
    ModelCfg {
        default,
        model,
    }
    AgentCfg {
        disabled_toolsets,
    }
}

crate::native::patterns::compiled!(
    SKILLS_BLOCK_PATTERN,
    r#"(?s)<available_skills>.*?</available_skills>"#
);

crate::native::patterns::compiled!(
    NAMES_ONLY_LINE_PATTERN,
    r#"^  .+ \[names only\]: (?P<names>.+)$"#
);

crate::native::inputs::fields! {
    @module result_inputs;
    Data {
        skills_breakdown || [],
        toolsets_breakdown || [],
    }
    Tool {
        function,
        name => "",
    }
}

pub const SKILLS_TABLE_LIMIT: usize = 20;

crate::native::inputs::fields! {
    @module runtime_inputs;
    Cfg {
        agent || {},
    }
    ModelCfg {
        model || "",
    }
}

crate::native::inputs::required! {
    Data {
        model,
        platform,
        sections,
        system_prompt,
        tools,
    }
    Fn {
        name,
    }
    Sk {
        index_line_bytes,
        name,
        skill_md_bytes,
    }
    Sp {
        bytes,
        chars,
    }
    Tools {
        count,
        json_bytes,
    }
    Ts {
        json_bytes,
        tool_count,
        toolset,
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ModelCfg {
        default_or_model ["default", "model"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    AgentCfg {
        disabled_toolsets,
    }
    Fn {
        name,
    }
    Frontmatter {
        name,
    }
    ModelCfg {
        default_field ["default"],
    }
}
