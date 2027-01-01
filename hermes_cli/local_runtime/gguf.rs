//! Bounded GGUF v2/v3 metadata reader. Tensor payloads remain on disk.
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
};
pub const MAX_LAYERS: usize = 65536;
const MAX_PARTS: usize = 1024;
const MAX_STRING: u64 = 16 << 20;
fn bad() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        "invalid or oversized GGUF header",
    )
}
fn add(total: &mut u64, amount: u64) -> io::Result<()> {
    *total = total.checked_add(amount).ok_or_else(bad)?;
    Ok(())
}
fn suffix(stem: &str) -> Option<(&str, usize, usize)> {
    let (head, count) = stem.rsplit_once("-of-")?;
    let (name, part) = head.rsplit_once('-')?;
    if ![part, count]
        .iter()
        .all(|s| s.len() == 5 && s.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some((name, part.parse().ok()?, count.parse().ok()?))
}
pub fn model_id_from_stem(stem: &str) -> &str {
    suffix(stem).map_or(stem, |v| v.0)
}
pub fn split_parts(path: &Path) -> io::Result<Option<Vec<PathBuf>>> {
    let Some((name, part, n)) = path
        .file_name()
        .and_then(|v| v.to_str())
        .and_then(|s| s.strip_suffix(".gguf"))
        .and_then(suffix)
    else {
        return Ok(None);
    };
    if n > MAX_PARTS || part == 0 || part > n {
        return Err(bad());
    }
    if n == 1 {
        return Ok(None);
    }
    Ok(Some(
        (1..=n)
            .map(|i| path.with_file_name(format!("{name}-{i:05}-of-{n:05}.gguf")))
            .collect(),
    ))
}
#[derive(Clone, Debug, Default)]
pub struct GGUFHeader {
    pub path: PathBuf,
    pub version: u32,
    pub metadata: BTreeMap<String, Value>,
    pub n_tensors: u64,
    pub tensor_bytes: u64,
    pub embd_table_bytes: u64,
    pub ffn_block_bytes: BTreeMap<usize, u64>,
    pub lazy_candidate_bytes: BTreeMap<String, u64>,
    pub recurrent_blocks: BTreeSet<usize>,
}
impl GGUFHeader {
    pub fn architecture(&self) -> &str {
        self.metadata
            .get("general.architecture")
            .and_then(Value::as_str)
            .unwrap_or_default()
    }
    fn key(&self, suffix: &str) -> Option<&Value> {
        self.metadata
            .get(&format!("{}.{suffix}", self.architecture()))
    }
    pub fn arch_int(&self, key: &str) -> u64 {
        self.key(key).and_then(Value::as_u64).unwrap_or_default()
    }
    pub fn lazy_bytes(&self) -> u64 {
        if matches!(self.architecture(), "qwen4exp" | "gemma4") {
            self.lazy_candidate_bytes
                .get("per_layer_token_embd.weight")
                .copied()
                .filter(|v| *v > 4u64 << 30)
                .unwrap_or_default()
        } else {
            0
        }
    }
    pub fn recurrent_state_bytes(&self) -> u64 {
        let inner = self.arch_int("ssm.inner_size");
        let state = self.arch_int("ssm.state_size");
        if inner == 0 || state == 0 {
            return 0;
        }
        let conv = inner.saturating_add(
            self.arch_int("ssm.group_count")
                .saturating_mul(2)
                .saturating_mul(state),
        );
        inner
            .saturating_mul(state)
            .saturating_add(
                self.arch_int("ssm.conv_kernel")
                    .saturating_sub(1)
                    .saturating_mul(conv),
            )
            .saturating_mul(4)
            .saturating_mul(self.recurrent_blocks.len() as u64)
    }
    pub fn n_layer(&self) -> u64 {
        self.arch_int("block_count")
    }
    pub fn n_ctx_train(&self) -> u64 {
        self.arch_int("context_length")
    }
    pub fn n_embd(&self) -> u64 {
        self.arch_int("embedding_length")
    }
    pub fn sliding_window(&self) -> u64 {
        self.arch_int("attention.sliding_window")
    }
    pub fn expert_count(&self) -> u64 {
        self.arch_int("expert_count")
    }
    pub fn full_attention_interval(&self) -> u64 {
        self.arch_int("full_attention_interval")
    }
    pub fn key_length_swa(&self) -> u64 {
        self.arch_int("attention.key_length_swa")
    }
    pub fn value_length_swa(&self) -> u64 {
        self.arch_int("attention.value_length_swa")
    }
    pub fn sliding_window_pattern_period(&self) -> u64 {
        self.arch_int("attention.sliding_window_pattern")
    }
    pub fn sliding_window_pattern(&self) -> Option<Vec<bool>> {
        let a = self.key("attention.sliding_window_pattern")?.as_array()?;
        (a.len() <= MAX_LAYERS).then(|| {
            a.iter()
                .map(|x| x == true || x.as_u64().is_some_and(|n| n != 0))
                .collect()
        })
    }
    pub fn n_vocab(&self) -> u64 {
        let n = self.arch_int("vocab_size");
        if n != 0 {
            n
        } else {
            self.metadata
                .get("tokenizer.ggml.tokens")
                .and_then(Value::as_array)
                .map_or(0, |a| a.len() as u64)
        }
    }
    pub fn sampling_defaults(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (key, value) in &self.metadata {
            if !key.starts_with("general.sampling.") {
                continue;
            }
            let name = match key.rsplit('.').next().unwrap_or_default() {
                "temp" | "temperature" => "temp",
                "top_p" => "top-p",
                "top_k" => "top-k",
                "min_p" => "min-p",
                "repeat_penalty" => "repeat-penalty",
                "presence_penalty" => "presence-penalty",
                _ => continue,
            };
            if let Some(n) = value.as_f64() {
                let s = format!("{n:.4}");
                let v = s.trim_end_matches('0').trim_end_matches('.');
                out.insert(name.into(), if v == "-0" { "0" } else { v }.to_owned());
            }
        }
        out
    }
    pub fn n_head(&self) -> u64 {
        let key = "attention.head_count";
        self.key(key)
            .and_then(Value::as_array)
            .and_then(|a| a.iter().filter_map(Value::as_u64).max())
            .unwrap_or_else(|| self.arch_int(key))
    }
    pub fn head_counts_kv(&self) -> io::Result<Vec<u64>> {
        let key = "attention.head_count_kv";
        let n = self.n_layer();
        if n > MAX_LAYERS as u64 {
            return Err(bad());
        }
        if let Some(a) = self.key(key).and_then(Value::as_array) {
            if a.len() > MAX_LAYERS || n > 0 && a.len() as u64 != n {
                return Err(bad());
            }
            return a.iter().map(|v| v.as_u64().ok_or_else(bad)).collect();
        }
        let h = self.arch_int(key);
        let interval = self.full_attention_interval().max(1);
        Ok((1..=n)
            .map(|i| if i % interval == 0 { h } else { 0 })
            .collect())
    }
    pub fn looped_blocks(&self) -> io::Result<Vec<usize>> {
        let start = self.arch_int("loop.start");
        let end = self.arch_int("loop.end").min(self.n_layer());
        let repeats = self.arch_int("loop.count").saturating_sub(1);
        if start >= end || repeats == 0 {
            return Ok(vec![]);
        }
        if self
            .n_layer()
            .saturating_add((end - start).saturating_mul(repeats))
            > MAX_LAYERS as u64
        {
            return Err(bad());
        }
        Ok((0..repeats)
            .flat_map(|_| start as usize..end as usize)
            .collect())
    }
    pub fn head_dim_k(&self) -> u64 {
        let n = self.arch_int("attention.key_length");
        if n == 0 {
            self.n_embd().checked_div(self.n_head()).unwrap_or_default()
        } else {
            n
        }
    }
    pub fn head_dim_v(&self) -> u64 {
        let n = self.arch_int("attention.value_length");
        if n == 0 {
            self.head_dim_k()
        } else {
            n
        }
    }
}
fn type_size(t: u32) -> io::Result<(u64, u64)> {
    Ok(match t {
        0 => (4, 1),
        1 => (2, 1),
        2 => (18, 32),
        3 => (20, 32),
        6 => (22, 32),
        7 => (24, 32),
        8 => (34, 32),
        9 => (36, 32),
        10 => (84, 256),
        11 => (110, 256),
        12 => (144, 256),
        13 => (176, 256),
        14 => (210, 256),
        15 => (292, 256),
        16 => (66, 256),
        17 => (74, 256),
        18 => (98, 256),
        19 => (50, 256),
        20 => (18, 32),
        21 => (110, 256),
        22 => (82, 256),
        23 => (136, 256),
        24 => (1, 1),
        25 => (2, 1),
        26 => (4, 1),
        27 => (8, 1),
        28 => (8, 1),
        29 => (56, 256),
        30 => (2, 1),
        39 => (17, 32),
        40 => (36, 64),
        41 => (18, 128),
        42 => (18, 64),
        _ => return Err(bad()),
    })
}
struct Budget {
    bytes: u64,
    values: u64,
    tensors: u64,
    keys: u64,
}
impl Default for Budget {
    fn default() -> Self {
        Self {
            bytes: 256 << 20,
            values: 2_000_000,
            tensors: 1_000_000,
            keys: 65_536,
        }
    }
}
fn take(b: &mut u64, n: u64) -> io::Result<()> {
    *b = b.checked_sub(n).ok_or_else(bad)?;
    Ok(())
}
struct Reader<'a, R> {
    r: R,
    b: &'a mut Budget,
}
impl<R: Read> Reader<'_, R> {
    fn raw<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        take(&mut self.b.bytes, N as u64)?;
        let mut data = [0; N];
        self.r.read_exact(&mut data)?;
        Ok(data)
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.raw()?))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.raw()?))
    }
    fn string(&mut self) -> io::Result<String> {
        let n = self.u64()?;
        if n > MAX_STRING {
            return Err(bad());
        }
        take(&mut self.b.bytes, n)?;
        let mut data = vec![0; n as usize];
        self.r.read_exact(&mut data)?;
        String::from_utf8(data).map_err(|_| bad())
    }
    fn value(&mut self, kind: u32, depth: u32) -> io::Result<Value> {
        if depth > 8 || kind > 12 {
            return Err(bad());
        }
        take(&mut self.b.values, 1)?;
        let v = match kind {
            0 => json!(self.raw::<1>()?[0]),
            1 => json!(i8::from_le_bytes(self.raw()?)),
            2 => json!(u16::from_le_bytes(self.raw()?)),
            3 => json!(i16::from_le_bytes(self.raw()?)),
            4 => json!(self.u32()?),
            5 => json!(i32::from_le_bytes(self.raw()?)),
            6 => json!(f32::from_le_bytes(self.raw()?)),
            7 => match self.raw::<1>()?[0] {
                0 => json!(false),
                1 => json!(true),
                _ => return Err(bad()),
            },
            8 => Value::String(self.string()?),
            9 => {
                let element = self.u32()?;
                let n = self.u64()?;
                if n > self.b.values || element > 12 {
                    return Err(bad());
                }
                let mut items = Vec::new();
                for _ in 0..n {
                    items.push(self.value(element, depth + 1)?)
                }
                Value::Array(items)
            }
            10 => json!(self.u64()?),
            11 => json!(i64::from_le_bytes(self.raw()?)),
            12 => json!(f64::from_le_bytes(self.raw()?)),
            _ => return Err(bad()),
        };
        if v.is_null() {
            return Err(bad());
        }
        Ok(v)
    }
    fn part(mut self, path: &Path) -> io::Result<GGUFHeader> {
        if self.raw::<4>()? != *b"GGUF" {
            return Err(bad());
        }
        let version = self.u32()?;
        if !matches!(version, 2 | 3) {
            return Err(bad());
        }
        let n_tensors = self.u64()?;
        let n_keys = self.u64()?;
        take(&mut self.b.tensors, n_tensors)?;
        take(&mut self.b.keys, n_keys)?;
        let mut h = GGUFHeader {
            path: path.into(),
            version,
            n_tensors,
            ..Default::default()
        };
        for _ in 0..n_keys {
            let key = self.string()?;
            let kind = self.u32()?;
            if key.is_empty()
                || key.len() > 65535
                || h.metadata.insert(key, self.value(kind, 0)?).is_some()
            {
                return Err(bad());
            }
        }
        if h.n_layer() > MAX_LAYERS as u64 {
            return Err(bad());
        }
        for _ in 0..n_tensors {
            let name = self.string()?;
            let dimensions = self.u32()?;
            if name.is_empty() || !(1..=4).contains(&dimensions) {
                return Err(bad());
            }
            let mut elems = 1u64;
            for _ in 0..dimensions {
                let n = self.u64()?;
                if n == 0 {
                    return Err(bad());
                }
                elems = elems.checked_mul(n).ok_or_else(bad)?;
            }
            let (size, block) = type_size(self.u32()?)?;
            let offset = self.u64()?;
            if elems % block != 0 {
                return Err(bad());
            }
            let bytes = (elems / block).checked_mul(size).ok_or_else(bad)?;
            offset.checked_add(bytes).ok_or_else(bad)?;
            add(&mut h.tensor_bytes, bytes)?;
            if name == "token_embd.weight" {
                h.embd_table_bytes = bytes
            } else if name == "per_layer_token_embd.weight" {
                h.lazy_candidate_bytes.insert(name, bytes);
            } else if let Some((index, field)) =
                name.strip_prefix("blk.").and_then(|x| x.split_once('.'))
            {
                if let Ok(i) = index.parse::<usize>() {
                    if i >= MAX_LAYERS {
                        return Err(bad());
                    }
                    if field.starts_with("ffn_") && field.ends_with(".weight") {
                        add(h.ffn_block_bytes.entry(i).or_default(), bytes)?
                    }
                    if field == "ssm_conv1d.weight" {
                        h.recurrent_blocks.insert(i);
                    }
                }
            }
        }
        Ok(h)
    }
}
pub fn parse_gguf_header(r: impl Read) -> io::Result<GGUFHeader> {
    Reader {
        r,
        b: &mut Budget::default(),
    }
    .part(Path::new(""))
}
pub fn read_gguf_header(path: &Path) -> io::Result<GGUFHeader> {
    let mut budget = Budget::default();
    let mut parts = split_parts(path)?
        .unwrap_or_else(|| vec![path.into()])
        .into_iter();
    let mut read = |p: PathBuf| {
        if !p.is_file() {
            return Err(bad());
        }
        Reader {
            r: BufReader::new(File::open(&p)?),
            b: &mut budget,
        }
        .part(&p)
    };
    let mut all = read(parts.next().ok_or_else(bad)?)?;
    for p in parts {
        let h = read(p)?;
        if h.version != all.version
            || !h.architecture().is_empty() && h.architecture() != all.architecture()
        {
            return Err(bad());
        }
        add(&mut all.n_tensors, h.n_tensors)?;
        add(&mut all.tensor_bytes, h.tensor_bytes)?;
        add(&mut all.embd_table_bytes, h.embd_table_bytes)?;
        for (k, v) in h.ffn_block_bytes {
            add(all.ffn_block_bytes.entry(k).or_default(), v)?
        }
        all.lazy_candidate_bytes.extend(h.lazy_candidate_bytes);
        all.recurrent_blocks.extend(h.recurrent_blocks);
    }
    all.path = path.into();
    Ok(all)
}
crate::native::records::snapshot! {
    dataclass(frozen = false, keyword_only = false)
    GGUFHeader {
        path,
        version,
        metadata => {},
        n_tensors => 0,
        tensor_bytes => 0,
        embd_table_bytes => 0,
        ffn_block_bytes => {},
        lazy_candidate_bytes => {},
        recurrent_blocks => [],
    }
}

crate::native::patterns::compiled!(SPLIT_PART_PATTERN, r#"-(\d{5})-of-(\d{5})\.gguf$"#);

crate::native::patterns::compiled!(PART_SUFFIX_PATTERN, r#"-\d{5}-of-\d{5}$"#);

crate::native::patterns::compiled!(FFN_WEIGHT_PATTERN, r#"\A(?:blk\.(\d+)\.ffn_.*\.weight)"#);

crate::native::patterns::compiled!(SSM_CONV_PATTERN, r#"\A(?:blk\.(\d+)\.ssm_conv1d\.weight)"#);

pub const LAZY_READ_MIN_BYTES: u64 = 4 << 30;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quantized_header_and_limits() {
        let mut buf = b"GGUF".to_vec();
        buf.extend(3u32.to_le_bytes());
        buf.extend(1u64.to_le_bytes());
        buf.extend(0u64.to_le_bytes());
        let name = b"blk.2.ffn_up.weight";
        buf.extend((name.len() as u64).to_le_bytes());
        buf.extend(name);
        buf.extend(1u32.to_le_bytes());
        buf.extend(64u64.to_le_bytes());
        buf.extend(8u32.to_le_bytes());
        buf.extend(0u64.to_le_bytes());
        let h = parse_gguf_header(buf.as_slice()).unwrap();
        assert_eq!(h.ffn_block_bytes[&2], 68);
        assert!(parse_gguf_header(&buf[..buf.len() - 1]).is_err());
        buf[24..32].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(parse_gguf_header(buf.as_slice()).is_err());
        assert_eq!(model_id_from_stem("model-00002-of-00004"), "model");
        assert!(split_parts(Path::new("model-00001-of-99999.gguf")).is_err());
    }
}
