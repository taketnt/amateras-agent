//! Bound outbound screenshot history. Only tool results can be retired.
//! Probe the leading bytes locally, without opening URLs or decoding pixels.
use serde_json::Value;
use std::collections::HashSet;

pub const OUTBOUND_IMAGE_LIMIT: usize = 20;
pub const OUTBOUND_IMAGE_HARD_LIMIT: usize = 100;
pub const OUTBOUND_IMAGE_BUDGET_BYTES: usize = 24_000_000;
pub const IMAGE_EVICTION_BATCH: usize = 8;
pub const OUTBOUND_IMAGE_FLOOR: usize = 3;
pub const MANY_IMAGE_DIMENSION_LIMIT: u32 = 2000;

pub fn image_dimensions_from_bytes(raw: &[u8]) -> Option<(u32, u32)> {
    if raw.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some((
            u32::from_be_bytes(raw.get(16..20)?.try_into().ok()?),
            u32::from_be_bytes(raw.get(20..24)?.try_into().ok()?),
        ));
    }
    let mut bytes = raw.strip_prefix(b"\xff\xd8")?;
    while !bytes.is_empty() {
        let start = bytes.iter().position(|b| *b == 255)?;
        bytes = &bytes[start..];
        let end = bytes.iter().position(|b| *b != 255)?;
        let marker = bytes[end];
        bytes = &bytes[end + 1..];
        match marker {
            0xd0..=0xd8 => continue,
            0xda | 0xd9 => return None,
            _ => {}
        }
        let length = usize::from(u16::from_be_bytes(bytes.get(..2)?.try_into().ok()?));
        if length < 2 || length > bytes.len() {
            return None;
        }
        if matches!(marker,0xc0..=0xc3|0xc5..=0xc7|0xc9..=0xcb|0xcd..=0xcf) && length >= 7 {
            let height = u16::from_be_bytes([bytes[3], bytes[4]]);
            let width = u16::from_be_bytes([bytes[5], bytes[6]]);
            return Some((width.into(), height.into()));
        }
        bytes = &bytes[length..];
    }
    None
}
pub fn image_max_side_from_data(data: &str) -> Option<u32> {
    let encoded = if data.starts_with("data:") {
        let (header, data) = data.split_once(',')?;
        if !header.ends_with(";base64") {
            return None;
        }
        data
    } else {
        data
    };
    let encoded = encoded.trim();
    let size = encoded.len().min(32768) / 4 * 4;
    let prefix = crate::session_rules::api_payloads::decode_base64(encoded.get(..size)?)?;
    let (w, h) = image_dimensions_from_bytes(&prefix)?;
    (w > 0 && h > 0).then_some(w.max(h))
}
pub fn within_many_image_limit(data: &str) -> bool {
    image_max_side_from_data(data).is_some_and(|v| v <= MANY_IMAGE_DIMENSION_LIMIT)
}
pub fn outbound_image_block_limit(many_image_safe: bool) -> usize {
    if many_image_safe {
        OUTBOUND_IMAGE_HARD_LIMIT
    } else {
        OUTBOUND_IMAGE_LIMIT
    }
}

#[derive(Default, Clone, Copy, Debug)]
pub struct ImageLoad {
    pub blocks: usize,
    pub bytes: usize,
}
impl ImageLoad {
    pub fn add_part(&mut self, part: &Value) {
        self.blocks = self.blocks.saturating_add(1);
        self.bytes = self.bytes.saturating_add(source(part).len());
    }
}
pub(crate) fn source(part: &Value) -> &str {
    part["image_url"]["url"]
        .as_str()
        .or_else(|| part["image_url"].as_str())
        .or_else(|| part["source"]["data"].as_str())
        .unwrap_or_default()
}
#[derive(Clone, Copy)]
pub struct ImageBudget {
    pub ceiling: usize,
    pub bytes: usize,
    pub batch: usize,
    pub floor: usize,
}
impl ImageBudget {
    pub fn new(many_image_safe: bool) -> Self {
        Self {
            ceiling: outbound_image_block_limit(many_image_safe),
            bytes: OUTBOUND_IMAGE_BUDGET_BYTES,
            batch: IMAGE_EVICTION_BATCH,
            floor: OUTBOUND_IMAGE_FLOOR,
        }
    }
    // Scan the prefixes once, keeping the longest admissible window for
    // each arrival. A large new screenshot must not bring older ones back.
    pub fn retire_count(self, newest_first: &[ImageLoad], reserved: ImageLoad) -> usize {
        let mut largest = 0usize;
        let mut window = 0usize;
        let mut used_bytes = 0u128;
        let mut used_blocks = 0u128;
        let over_reserved = reserved.blocks > self.ceiling;
        for (total, load) in newest_first.iter().rev().enumerate() {
            let total = total + 1;
            window += 1;
            used_bytes += load.bytes as u128;
            used_blocks += load.blocks as u128;
            while window > 0
                && (used_bytes + reserved.bytes as u128 > self.bytes as u128
                    || (!over_reserved
                        && used_blocks + reserved.blocks as u128 > self.ceiling as u128))
            {
                let removed = newest_first[newest_first.len() - total + window - 1];
                used_bytes -= removed.bytes as u128;
                used_blocks -= removed.blocks as u128;
                window -= 1;
            }
            let floor = total.min(self.floor);
            let cut = if over_reserved && reserved.bytes <= self.bytes && window >= floor {
                let quantum = self.batch.min(window - floor + 1).max(1);
                (total - floor) / quantum * quantum
            } else if over_reserved {
                total
            } else {
                let quantum = self.batch.min(window.saturating_sub(floor)).max(1);
                (total - window)
                    .div_ceil(quantum)
                    .saturating_mul(quantum)
                    .min(total)
            };
            largest = largest.max(cut);
        }
        largest
    }
}
pub fn latched_retire_count(
    count: usize,
    ids: &[Option<&str>],
    retired: &mut HashSet<String>,
) -> usize {
    let mut cut = count.min(ids.len());
    if let Some(i) = ids
        .iter()
        .position(|v| v.is_some_and(|id| !id.is_empty() && retired.contains(id)))
    {
        cut = cut.max(ids.len() - i);
    }
    retired.extend(
        ids[ids.len() - cut..]
            .iter()
            .flatten()
            .filter(|v| !v.is_empty())
            .map(|v| (*v).to_owned()),
    );
    cut
}

pub const DIMENSION_PROBE_CHARS: usize = 32 * 1024;

#[cfg(test)]
mod outbound_image_tests {
    use super::*;
    use serde_json::json;

    fn png(width: u32, height: u32) -> Vec<u8> {
        let mut raw = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        raw.extend_from_slice(&width.to_be_bytes());
        raw.extend_from_slice(&height.to_be_bytes());
        raw
    }
    #[test]
    fn dimensions_only_read_the_header() {
        for (w, h) in [(1, 1), (2000, 2001), (1920, 1080), (u32::MAX, 1)] {
            let raw = png(w, h);
            assert_eq!(image_dimensions_from_bytes(&raw), Some((w, h)));
            for n in 0..24 {
                assert_eq!(image_dimensions_from_bytes(&raw[..n]), None);
            }
        }
        for marker in [
            0xc0, 0xc1, 0xc2, 0xc3, 0xc5, 0xc6, 0xc7, 0xc9, 0xca, 0xcb, 0xcd, 0xce, 0xcf,
        ] {
            let raw = [
                255, 216, 255, 255, 224, 0, 4, 0, 0, 255, marker, 0, 7, 8, 0, 20, 0, 30,
            ];
            assert_eq!(image_dimensions_from_bytes(&raw), Some((30, 20)));
            for n in 0..raw.len() {
                assert_eq!(image_dimensions_from_bytes(&raw[..n]), None);
            }
        }
    }
    #[test]
    fn invalid_segments_never_read_through_scan_data() {
        for seg in [
            vec![255, 218],
            vec![255, 217],
            vec![255, 224, 0, 1],
            vec![255, 224, 255, 255],
        ] {
            let raw = [vec![255, 216], seg, vec![255, 192, 0, 7, 8, 0, 1, 0, 2]].concat();
            assert_eq!(image_dimensions_from_bytes(&raw), None);
        }
        for raw in [
            "",
            "GIF",
            "https://example.invalid/photo",
            "data:image/png,abc",
            "data:;base64",
            "日".repeat(20000).as_str(),
        ] {
            assert!(!within_many_image_limit(raw));
        }
    }
    const SMALL: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB";
    #[test]
    fn data_or_bare_uses_longest_side() {
        for raw in [
            SMALL,
            &format!("data:image/png;base64,{SMALL}"),
            &format!("{SMALL}{}", "A".repeat(100000)),
        ] {
            assert_eq!(image_max_side_from_data(raw), Some(1));
            assert!(within_many_image_limit(raw));
        }
        assert!(!within_many_image_limit("iVBORw0KGgoAAAANSUhEUgAAA+gAABAA"));
        assert!(!within_many_image_limit("iVBORw0KGgoAAAANSUhEUgAAAAAAAAAB"));
    }
    fn load(blocks: usize, bytes: usize) -> ImageLoad {
        ImageLoad { blocks, bytes }
    }
    #[test]
    fn tight_and_relaxed_limits() {
        for (safe, limit) in [(true, 100), (false, 20)] {
            let budget = ImageBudget::new(safe);
            for (n, expected) in [
                (limit - 1, 0),
                (limit, 0),
                (limit + 1, 8),
                (limit + 8, 8),
                (limit + 9, 16),
            ] {
                assert_eq!(
                    budget.retire_count(&vec![load(1, 100); n], load(0, 0)),
                    expected
                );
            }
        }
    }
    #[test]
    fn byte_pressure_takes_precedence_over_floor() {
        let b = ImageBudget::new(true);
        assert_eq!(b.retire_count(&[load(1, 24_000_000)], load(0, 0)), 0);
        for n in [1, 2, 3, 8, 9, 100] {
            let carriers = vec![load(1, 1000); n];
            assert_eq!(b.retire_count(&carriers, load(5, 24_000_000)), n);
            assert_eq!(b.retire_count(&carriers, load(101, 24_000_000)), n);
            assert_eq!(
                b.retire_count(&carriers, load(0, 23_998_000)),
                n.saturating_sub(2)
            );
        }
    }
    fn reference(b: ImageBudget, rows: &[ImageLoad], r: ImageLoad) -> usize {
        (0..rows.len())
            .map(|i| {
                let slice = &rows[i..];
                let n = slice.len();
                let floor = b.floor.min(n);
                let fits_bytes = |k: usize| {
                    r.bytes + slice[..k].iter().map(|v| v.bytes).sum::<usize>() <= b.bytes
                };
                let fits = |k: usize| {
                    fits_bytes(k)
                        && r.blocks + slice[..k].iter().map(|v| v.blocks).sum::<usize>()
                            <= b.ceiling
                };
                if fits(n) {
                    return 0;
                }
                if !fits(0) && fits_bytes(floor) {
                    let end = (floor..=n).rev().find(|k| fits_bytes(*k)).unwrap();
                    let stride = b.batch.min(end - floor + 1).max(1);
                    return (n - floor) / stride * stride;
                }
                let keep = (0..=n).rev().find(|k| fits(*k)).unwrap_or_default();
                let step = b.batch.min(keep.saturating_sub(floor)).max(1);
                let mut drop = 0;
                while drop < n && !fits(n - drop) {
                    drop = (drop + step).min(n)
                }
                drop
            })
            .max()
            .unwrap_or_default()
    }
    #[test]
    fn sliding_window_matches_independent_history_scan() {
        for ceiling in [0, 3, 9, 20] {
            for floor in [0, 1, 3, 7] {
                for batch in [1, 4, 8] {
                    let b = ImageBudget {
                        ceiling,
                        bytes: 80,
                        batch,
                        floor,
                    };
                    for reserved in [
                        load(0, 0),
                        load(2, 10),
                        load(3, 80),
                        load(30, 10),
                        load(30, 81),
                    ] {
                        let mut rows = Vec::new();
                        for n in 0..25 {
                            let got = b.retire_count(&rows, reserved);
                            assert_eq!(got,reference(b,&rows,reserved),"n={n} floor={floor} batch={batch} ceiling={ceiling} reserved={reserved:?}");
                            rows.insert(0, load(1 + (n * 7) % 4, 1 + (n * 9) % 23));
                        }
                    }
                }
            }
        }
    }
    #[test]
    fn retired_ids_never_restore_older_tool_images() {
        let ids = [Some("new"), Some("middle"), Some("old"), None, Some("")];
        let mut retired = HashSet::from(["middle".to_string()]);
        assert_eq!(latched_retire_count(0, &ids, &mut retired), 4);
        assert_eq!(
            retired,
            HashSet::from(["old".to_string(), "middle".to_string()])
        );
        assert_eq!(latched_retire_count(99, &ids, &mut retired), 5);
        assert_eq!(latched_retire_count(1, &[], &mut retired), 0);
    }
    #[test]
    fn an_unknown_upload_holds_the_whole_request_to_twenty() {
        use crate::agent::compaction::media::prepare_outbound_images;
        let mut rows=(0..20).map(|i|json!({"role":"tool","tool_call_id":i.to_string(),"content":[{"type":"image_url","image_url":SMALL}]})).collect::<Vec<_>>();
        rows.push(json!({"role":"user","content":[{"type":"image","source":{"data":SMALL}}]}));
        let mut retired = HashSet::new();
        assert_eq!(prepare_outbound_images(&mut rows, &mut retired), 0);
        rows[20]["content"][0]["source"]["data"] = json!("unknown");
        let mut copy = rows.clone();
        assert_eq!(prepare_outbound_images(&mut copy, &mut retired), 8);
        assert_eq!(copy[20], rows[20]);
        assert_eq!(copy[0]["content"][0]["type"], "text");
        assert_eq!(copy[8], rows[8]);
        assert_eq!(prepare_outbound_images(&mut rows[..20], &mut retired), 8);
    }
}
