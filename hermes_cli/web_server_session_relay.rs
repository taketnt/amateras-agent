use serde_json::Value;
pub const CLOSE_GATEWAY_UNAVAILABLE: u16 = 4513;
pub const CLOSE_GATEWAY_LOST: u16 = 4514;
pub fn sessions_mode(config: &Value) -> &'static str {
    let v = &config["dashboard"]["sessions"];
    if v.is_null()
        || v.as_str()
            .is_some_and(|s| s.trim().eq_ignore_ascii_case("gateway"))
    {
        "gateway"
    } else {
        "legacy"
    }
}
#[derive(Default)]
pub struct EarlyFrames(Vec<String>);
impl EarlyFrames {
    pub fn push(&mut self, frame: String) -> Result<(), u16> {
        if self.0.len() >= 64 || frame.len() > 1024 * 1024 {
            return Err(1009);
        }
        self.0.push(frame);
        Ok(())
    }
    pub fn drain(&mut self) -> impl Iterator<Item = String> + '_ {
        self.0.drain(..)
    }
}

crate::native::failure::named! {
    TicketProfileMismatch: ["RuntimeError", "Exception"],
}

pub const ORDERED_SHAPE_METHODS: &[&str] = &[
    "prompt.submit",
    "session.create",
    "session.resume",
    "session.activate",
];
