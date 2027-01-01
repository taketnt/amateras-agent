//! Interpret IOKit class-code and vendor-id properties supplied by the local OS host.
fn data_int(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() || bytes.len() > 8 {
        return None;
    }
    let mut buf = [0; 8];
    buf[..bytes.len()].copy_from_slice(bytes);
    Some(u64::from_le_bytes(buf))
}
pub fn display_vendor_ids<'a>(
    devices: impl IntoIterator<Item = (&'a [u8], Option<&'a [u8]>)>,
) -> Vec<String> {
    devices
        .into_iter()
        .take(256)
        .filter_map(|(class, vendor)| {
            if data_int(class)? >> 16 != 3 {
                return None;
            }
            Some(
                vendor
                    .and_then(data_int)
                    .map(|n| format!("{:04x}", n & 0xffff))
                    .unwrap_or_default(),
            )
        })
        .collect()
}

crate::native::inputs::required! {
    Read {
        class_code ["class-code"],
        vendor_id ["vendor-id"],
    }
}
