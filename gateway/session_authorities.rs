//! Registry for profile-specific owners. Paths are resolved by the local profile resolver.
use super::{
    session_contract::{AuthorityRefusal, SessionResult},
    session_hosted_members::ServedProfile,
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    time::Duration,
};
#[derive(Default, Clone)]
pub struct Starting(Arc<(Mutex<bool>, Condvar)>);
impl Starting {
    fn finish(&self) {
        let (mutex, ready) = &*self.0;
        *mutex.lock().unwrap_or_else(|e| e.into_inner()) = true;
        ready.notify_all();
    }
    pub fn wait(&self, timeout: Duration) -> bool {
        let (mutex, ready) = &*self.0;
        let guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
        let (done, _) = ready
            .wait_timeout_while(guard, timeout, |done| !*done)
            .unwrap_or_else(|e| e.into_inner());
        *done
    }
}
struct Slot<T> {
    home: PathBuf,
    name: Option<String>,
    authority: Option<T>,
    starting: Option<Starting>,
}
pub struct SessionAuthorities<T> {
    launch: PathBuf,
    slots: Vec<Slot<T>>,
    pub multiplexed: bool,
}
pub fn served_profile_name(home: &Path) -> &str {
    if home
        .parent()
        .and_then(Path::file_name)
        .is_some_and(|n| n == "profiles")
    {
        home.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("default")
    } else {
        "default"
    }
}
impl<T> SessionAuthorities<T> {
    pub fn new(launch: PathBuf, multiplexed: bool) -> Self {
        Self {
            launch,
            multiplexed,
            slots: Vec::new(),
        }
    }
    pub fn add(
        &mut self,
        home: PathBuf,
        authority: Option<T>,
        name: Option<String>,
    ) -> Result<(), &'static str> {
        if self.slots.iter().any(|s| s.home == home) {
            return Err("duplicate session authority");
        }
        if home != self.launch {
            self.multiplexed = true
        }
        let starting = authority.is_none().then(Starting::default);
        self.slots.push(Slot {
            home,
            name,
            authority,
            starting,
        });
        Ok(())
    }
    pub fn replace(&mut self, home: &Path, authority: T) -> Result<(), &'static str> {
        let slot = self
            .slots
            .iter_mut()
            .find(|s| s.home == home && s.authority.is_none())
            .ok_or("no reserved session authority slot")?;
        slot.authority = Some(authority);
        if let Some(start) = slot.starting.take() {
            start.finish()
        }
        Ok(())
    }
    pub fn remove(&mut self, home: &Path) -> Result<Option<T>, &'static str> {
        if home == self.launch {
            return Err("the launch session authority cannot be removed");
        }
        let Some(index) = self.slots.iter().position(|s| s.home == home) else {
            return Ok(None);
        };
        let slot = self.slots.remove(index);
        if let Some(start) = slot.starting {
            start.finish()
        }
        Ok(slot.authority)
    }
    pub fn starting(&self, matches: impl Fn(&Path) -> bool) -> Option<(&Path, Starting)> {
        self.slots.iter().find_map(|s| {
            s.starting
                .as_ref()
                .filter(|_| matches(&s.home))
                .map(|w| (s.home.as_path(), w.clone()))
        })
    }
    pub fn starting_homes(&self) -> Vec<&Path> {
        self.slots
            .iter()
            .filter(|s| s.starting.is_some())
            .map(|s| s.home.as_path())
            .collect()
    }
    pub fn for_home(&self, home: &Path) -> Option<&T> {
        self.slots
            .iter()
            .find(|s| s.home == home)?
            .authority
            .as_ref()
    }
    pub fn require(&self, home: &Path) -> SessionResult<&T> {
        self.for_home(home)
            .ok_or_else(|| AuthorityRefusal::new("profile_mismatch"))
    }
    pub fn active(&self, home: Option<&Path>) -> Option<&T> {
        self.for_home(home.filter(|_| self.multiplexed).unwrap_or(&self.launch))
    }
    pub fn serving(&self, retiring: impl Fn(&T) -> bool) -> Vec<&T> {
        self.slots
            .iter()
            .filter_map(|s| s.authority.as_ref())
            .filter(|a| !retiring(a))
            .collect()
    }
    pub fn local_bots(&self, retiring: impl Fn(&T) -> bool) -> Vec<ServedProfile> {
        let mut names = HashMap::new();
        let mut bots: Vec<_> = self
            .slots
            .iter()
            .filter_map(|slot| {
                let owner = slot.authority.as_ref()?;
                let canonical = served_profile_name(&slot.home);
                let name = slot
                    .name
                    .as_deref()
                    .filter(|n| !n.is_empty() && slot.home != self.launch)
                    .unwrap_or(canonical);
                *names.entry(name.to_owned()).or_insert(0usize) += 1;
                Some(ServedProfile {
                    name: name.into(),
                    home: slot.home.clone(),
                    retiring: retiring(owner),
                    problem: (name != canonical)
                        .then(|| "a linked profile home is not supported yet".into()),
                })
            })
            .collect();
        for bot in &mut bots {
            if names[&bot.name] > 1 {
                bot.problem = Some("two served homes answer to that name".into())
            }
        }
        bots
    }
}
impl<T> Drop for SessionAuthorities<T> {
    fn drop(&mut self) {
        for slot in &self.slots {
            if let Some(w) = &slot.starting {
                w.finish()
            }
        }
    }
}

crate::native::records::snapshot! {
    dataclass(frozen = true, keyword_only = false)
    pub struct LocalBot {
        name: String,
        home: std::path::PathBuf,
        authority: serde_json::Value,
        problem: Option<String> => null,
        retiring: bool => false,
    }
}
