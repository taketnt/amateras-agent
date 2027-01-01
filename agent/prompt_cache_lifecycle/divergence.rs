//! Prefix diagnostics retain piece kinds and digests, never raw prompts.
use serde_json::Value;
pub const PIECE_KEYS: [&str; 8] = [
    "model",
    "modelId",
    "tools",
    "toolConfig",
    "system",
    "instructions",
    "messages",
    "input",
];
pub type Pieces = Vec<(&'static str, [u8; 16])>;
fn marker(k: &str, v: &Value) -> bool {
    v.is_object()
        && ((k == "cache_control" && v["type"] == "ephemeral")
            || (k == "cachePoint" && v.get("type").is_some()))
}
fn rendered(v: &Value) -> Value {
    match v {
        Value::Object(o) => {
            let mut obj: serde_json::Map<String, Value> = o
                .iter()
                .filter(|(k, x)| !marker(k, x))
                .map(|(k, x)| (k.clone(), rendered(x)))
                .collect();
            if let Some([part]) = obj
                .get("content")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
            {
                if part
                    .as_object()
                    .is_some_and(|p| p.len() == 2 && p.contains_key("text"))
                    && part["type"] == "text"
                {
                    obj.insert("content".into(), part["text"].clone());
                }
            }
            Value::Object(obj)
        }
        Value::Array(a) => Value::Array(
            a.iter()
                .filter(|x| {
                    !x.as_object()
                        .is_some_and(|m| !m.is_empty() && m.iter().all(|(k, v)| marker(k, v)))
                })
                .map(rendered)
                .collect(),
        ),
        _ => v.clone(),
    }
}
fn digest(v: &Value) -> [u8; 16] {
    blake2b_128(rendered(v).to_string().as_bytes())
}
fn kind(item: &Value) -> &'static str {
    match item["role"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| item["type"].as_str())
    {
        Some("developer" | "system") => "system",
        Some("user") => "user",
        Some("assistant" | "reasoning" | "function_call") => "assistant",
        Some("tool" | "function_call_output") => "tool",
        _ => "other",
    }
}
fn present(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::Array(a) => !a.is_empty(),
        Value::Object(m) => !m.is_empty(),
        Value::String(s) => !s.is_empty(),
    }
}
pub fn request_pieces(api: &Value) -> Pieces {
    let mut pieces = vec![(
        "model",
        digest(if present(&api["model"]) {
            &api["model"]
        } else {
            &api["modelId"]
        }),
    )];
    for (field, label) in [
        ("tools", "tools"),
        ("toolConfig", "tools"),
        ("system", "system"),
        ("instructions", "system"),
    ] {
        if present(&api[field]) {
            pieces.push((label, digest(&api[field])));
        }
    }
    for field in ["messages", "input"] {
        if let Some(items) = api[field].as_array() {
            pieces.extend(items.iter().map(|item| (kind(item), digest(item))));
        }
    }
    pieces
}
pub fn diverged_at(previous: Option<&Pieces>, current: &Pieces) -> &'static str {
    let Some(prior) = previous.filter(|v| !v.is_empty()) else {
        return "unknown";
    };
    for (i, piece) in prior.iter().enumerate() {
        let Some(next) = current.get(i) else {
            return "truncated";
        };
        if piece != next {
            return piece.0;
        }
    }
    "none"
}
// RFC 7693, unkeyed 16-byte digest; same implementation as persistence/housekeeping/maintenance.
fn blake2b_128(input: &[u8]) -> [u8; 16] {
    const IV: [u64; 8] = [
        0x6a09e667f3bcc908,
        0xbb67ae8584caa73b,
        0x3c6ef372fe94f82b,
        0xa54ff53a5f1d36f1,
        0x510e527fade682d1,
        0x9b05688c2b3e6c1f,
        0x1f83d9abfb41bd6b,
        0x5be0cd19137e2179,
    ];
    const SIGMA: [[usize; 16]; 10] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
        [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
        [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
        [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
        [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
        [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
        [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
        [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
        [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
    ];
    fn mix(v: &mut [u64; 16], [a, b, c, d]: [usize; 4], x: u64, y: u64) {
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
        v[d] = (v[d] ^ v[a]).rotate_right(32);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(24);
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
        v[d] = (v[d] ^ v[a]).rotate_right(16);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(63);
    }
    let mut h = IV;
    h[0] ^= 0x01010010;
    let mut offset = 0;
    loop {
        let mut block = [0u8; 128];
        let n = (input.len() - offset).min(128);
        block[..n].copy_from_slice(&input[offset..offset + n]);
        offset += n;
        let mut m = [0; 16];
        for (word, chunk) in m.iter_mut().zip(block.chunks(8)) {
            *word = u64::from_le_bytes(chunk.try_into().unwrap())
        }
        let mut v = [0; 16];
        v[..8].copy_from_slice(&h);
        v[8..].copy_from_slice(&IV);
        v[12] ^= offset as u64;
        if offset == input.len() {
            v[14] = !v[14]
        }
        for s in SIGMA.iter().cycle().take(12) {
            for i in 0..4 {
                mix(
                    &mut v,
                    [i, i + 4, i + 8, i + 12],
                    m[s[2 * i]],
                    m[s[2 * i + 1]],
                );
            }
            for i in 0..4 {
                mix(
                    &mut v,
                    [i, 4 + (i + 1) % 4, 8 + (i + 2) % 4, 12 + (i + 3) % 4],
                    m[s[8 + 2 * i]],
                    m[s[9 + 2 * i]],
                );
            }
        }
        for i in 0..8 {
            h[i] ^= v[i] ^ v[i + 8]
        }
        if offset == input.len() {
            break;
        }
    }
    let mut out = [0; 16];
    out[..8].copy_from_slice(&h[0].to_le_bytes());
    out[8..].copy_from_slice(&h[1].to_le_bytes());
    out
}

crate::native::inputs::fields! {
    ApiKwargs {
        model,
        model_id ["modelId"],
    }
}

crate::native::inputs::fields! {
    @module result_inputs;
    Item {
        role,
        type_field ["type"],
    }
}

crate::native::inputs::fields! {
    @module runtime_inputs;
    Value {
        type_field ["type"],
    }
}

crate::native::inputs::required! {
    Part {
        text,
        type_field ["type"],
    }
}

crate::native::inputs::selectors! {
    @module membership;
    Value {
        type_field ["type"],
    }
}

crate::native::inputs::selectors! {
    @module alternatives;
    ApiKwargs {
        model_or_modelid ["model", "modelId"],
    }
    Item {
        role_or_type ["role", "type"],
    }
}

crate::native::inputs::fields! {
    @module option_inputs;
    Rendered {
        content,
    }
}

crate::native::inputs::assign! {
    Rendered {
        set_content ["content"],
    }
}

crate::native::inputs::checks! {
    Value {
        type_is_ephemeral ["type"] eq => "ephemeral",
    }
}
