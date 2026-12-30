//! Local JPEG projection with a lease check on both sides of the host capture.
use super::lease::Lease;
use std::sync::Mutex;
pub const THUMB_MAX: (u16, u16) = (960, 600);
static CAPTURE: Mutex<()> = Mutex::new(());
fn base64(data: &[u8]) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::from("data:image/jpeg;base64,");
    for b in data.chunks(3) {
        let n = (u32::from(b[0]) << 16)
            | (u32::from(*b.get(1).unwrap_or(&0)) << 8)
            | u32::from(*b.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i > b.len() {
                '='
            } else {
                DIGITS[((n >> (18 - i * 6)) & 63) as usize] as char
            });
        }
    }
    out
}
pub fn thumbnail_data_url(
    profile: &str,
    max: (u16, u16),
    quality: u8,
    lease: impl Fn(&str) -> Option<Lease>,
    approve: impl FnOnce(&str, i64) -> bool,
    grab: impl FnOnce(&str, i64, (u16, u16), u8) -> Option<Vec<u8>>,
) -> Option<String> {
    if profile.is_empty()
        || max.0 == 0
        || max.1 == 0
        || max.0 > THUMB_MAX.0
        || max.1 > THUMB_MAX.1
        || !(1..=100).contains(&quality)
    {
        return None;
    }
    let _guard = CAPTURE.lock().ok()?;
    let before = lease(profile)?;
    before.assert_agent_may_act().ok()?;
    if !approve(profile, before.epoch) {
        return None;
    }
    let jpeg = grab(profile, before.epoch, max, quality)?;
    let after = lease(profile)?;
    after.assert_agent_may_act().ok()?;
    if before.epoch != after.epoch || !jpeg.starts_with(&[255, 216]) || !jpeg.ends_with(&[255, 217])
    {
        return None;
    }
    Some(base64(&jpeg))
}

#[test]
fn image_requires_approval_and_stable_lease() {
    let lease = |_: &str| Lease::parse(r#"{"holder":"agent","epoch":1}"#, 0.);
    assert_eq!(
        thumbnail_data_url(
            "a",
            THUMB_MAX,
            72,
            lease,
            |_, _| false,
            |_, _, _, _| panic!()
        ),
        None
    );
    let capture = |_: &str, _, _, _| Some(vec![255, 216, 255, 217]);
    assert_eq!(
        thumbnail_data_url("a", THUMB_MAX, 72, lease, |_, _| true, capture).as_deref(),
        Some("data:image/jpeg;base64,/9j/2Q==")
    );
    let epoch = std::cell::Cell::new(0);
    assert!(thumbnail_data_url(
        "a",
        THUMB_MAX,
        72,
        |profile| {
            let mut current = lease(profile)?;
            epoch.set(epoch.get() + 1);
            current.epoch = epoch.get();
            Some(current)
        },
        |_, _| true,
        capture
    )
    .is_none());
}
