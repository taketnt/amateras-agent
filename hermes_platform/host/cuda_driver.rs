//! Driver facts from an explicitly supplied local driver reader. Never loads a library.
pub const MAX_DEVICES: usize = 16;
pub trait Driver {
    fn version(&self) -> Option<u32>;
    fn device_count(&self) -> Option<usize>;
    fn attribute(&self, index: usize, attribute: u32) -> Option<i32>;
}
pub fn cuda_driver_version(driver: &impl Driver) -> Option<(u32, u32)> {
    let encoded = driver.version().filter(|n| *n > 0)?;
    Some((encoded / 1000, encoded % 1000 / 10))
}
pub fn cuda_compute_capabilities(driver: &impl Driver) -> Vec<(i32, i32)> {
    (0..driver.device_count().unwrap_or(0).min(MAX_DEVICES))
        .map(|i| Some((driver.attribute(i, 75)?, driver.attribute(i, 76)?)))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}
