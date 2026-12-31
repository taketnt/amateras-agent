use std::sync::RwLock;
/// Hold only while reading or replacing the local snapshot.
#[derive(Default)]
pub struct SaveGate<T>(RwLock<T>);
impl<T> SaveGate<T> {
    pub fn new(value: T) -> Self {
        Self(RwLock::new(value))
    }
    pub fn read<R>(&self, f: impl FnOnce(&T) -> R) -> Result<R, u16> {
        let lock = self.0.read().map_err(|_| 503u16)?;
        Ok(f(&lock))
    }
    pub fn save<R>(&self, f: impl FnOnce(&mut T) -> R) -> Result<R, u16> {
        let mut lock = self.0.write().map_err(|_| 503u16)?;
        Ok(f(&mut lock))
    }
}
