pub use amateras_agent::agent::{
    skill_commands::{SkillIndex, SkillInputs},
    skill_utils::Roots,
};
use std::sync::atomic::{AtomicUsize, Ordering};
pub use std::{
    fs,
    path::{Path, PathBuf},
};

pub struct Tree(pub PathBuf);
impl Default for Tree {
    fn default() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(1);
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
        fs::create_dir_all(&base).unwrap();
        assert!(!base.is_symlink());
        let dir = base.join(format!(
            "owner-skills-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }
}
impl Drop for Tree {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
impl Tree {
    pub fn write(&self, path: &str, name: &str, desc: &str, meta: &str, body: &str) {
        let dir = self.0.join(path);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {desc}\n{meta}\n---\n{body}"),
        )
        .unwrap()
    }
    pub fn add(&self, path: &str, name: &str) {
        self.write(
            path,
            name,
            &format!("about {name}"),
            "",
            &format!("body {name} ${{HERMES_SESSION_ID}}"),
        )
    }
    pub fn inputs(&self) -> SkillInputs {
        let mut source = SkillInputs::local(Roots::local(self.0.join("skills")));
        source
            .plugins
            .insert("Addon".into(), self.0.join("plugins"));
        source.interactive = true;
        source
    }
    pub fn project(&self) -> PathBuf {
        let project = self.0.join("repo");
        fs::create_dir_all(project.join(".git")).unwrap();
        project
    }
}
