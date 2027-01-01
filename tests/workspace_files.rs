use amateras_agent::hermes_cli::{
    dashboard_auth::base::{Principal, Source},
    web_routers::files::WorkspaceFiles,
    web_server_app::{App, Request},
};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::{SystemTime, UNIX_EPOCH},
};
const LIST: &str = "/api/fs/list?path=~/work";
const CWD: &str = "/api/fs/default-cwd";
const GIT: &str = "/api/fs/git-root?path=~/work";
const STAT: &str = "/api/fs/stat?path=~/work";
struct Root(PathBuf);
impl Root {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join("tmp");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!(
            "workspace-files-{}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        let root = Self(root.canonicalize().unwrap());
        root.dir("");
        root
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join("work").join(name)
    }
    fn dir(&self, name: &str) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(&path).unwrap();
        path
    }
    fn file(&self, name: &str, text: &str) -> PathBuf {
        let path = self.path(name);
        fs::write(&path, text).unwrap();
        path
    }
    fn host(&self) -> WorkspaceFiles {
        WorkspaceFiles::new("default", &self.0, &self.path(""), Some("feature/docs")).unwrap()
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap()
    }
}
fn read(host: &WorkspaceFiles, target: &str) -> Result<Value, u16> {
    let origin = "https://app.example";
    let p = Principal {
        user: "alice".into(),
        provider: "local".into(),
        source: Source::Session,
        profile: Some("default".into()),
        local_owner: false,
    };
    let req = Request {
        method: "GET",
        target,
        host: "app.example",
        origin: Some(origin),
        length: None,
        content_type: None,
        principal: Some(&p),
    };
    App::new(origin, "", 65536, "webapp")
        .unwrap()
        .dispatch(req, &[][..], host)
}
fn get(host: &WorkspaceFiles, target: &str) -> Value {
    read(host, target).unwrap_or_else(|status| panic!("{target}: {status}"))
}
fn names(v: &Value) -> Vec<&str> {
    v["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect()
}
mod listing {
    use super::*;
    #[test]
    fn empty() {
        let r = Root::new();
        assert_eq!(get(&r.host(), LIST), json!({"entries":[]}))
    }
    #[test]
    fn directory() {
        let r = Root::new();
        let path = r.dir("src");
        assert_eq!(
            get(&r.host(), LIST),
            json!({"entries":[{"name":"src","path":path,"isDirectory":true}]})
        )
    }
    #[test]
    fn regular() {
        let r = Root::new();
        let path = r.file("README.md", "private");
        assert_eq!(
            get(&r.host(), LIST),
            json!({"entries":[{"name":"README.md","path":path,"isDirectory":false}]})
        )
    }
    #[test]
    fn order() {
        let r = Root::new();
        r.dir("Zebra");
        r.dir("cat");
        r.file("a", "");
        r.file("B", "");
        r.file("z", "");
        assert_eq!(
            names(&get(&r.host(), LIST)),
            ["cat", "Zebra", "a", "B", "z"]
        )
    }
    #[test]
    fn dotfiles() {
        let r = Root::new();
        r.file(".gitignore", "");
        r.file(".editorconfig", "");
        assert_eq!(
            names(&get(&r.host(), LIST)),
            [".editorconfig", ".gitignore"]
        )
    }
    #[test]
    fn unicode() {
        let r = Root::new();
        r.file("設定.txt", "abc");
        assert_eq!(names(&get(&r.host(), LIST)), ["設定.txt"])
    }
    #[test]
    fn spaces() {
        let r = Root::new();
        let child = r.dir("sub dir");
        r.file("sub dir/file", "abc");
        let mut h = r.host();
        h.capture(&child).unwrap();
        assert_eq!(names(&get(&h, &format!("{LIST}/sub%20dir"))), ["file"])
    }
    #[test]
    fn encoded_percent() {
        let r = Root::new();
        let path = r.file("x%2fy", "abc");
        let h = r.host();
        assert_eq!(get(&h, &format!("{STAT}/x%252fy"))["path"], json!(path))
    }
    #[test]
    fn generated() {
        let r = Root::new();
        for name in [
            ".git",
            ".svn",
            ".hg",
            "target",
            "build",
            "dist",
            "node_modules",
            "__pycache__",
            ".venv",
            "venv",
            ".next",
            ".turbo",
            ".cache",
        ] {
            r.dir(name);
        }
        r.dir("builder");
        r.dir("build2");
        assert_eq!(names(&get(&r.host(), LIST)), ["build2", "builder"])
    }
    #[test]
    fn absolute() {
        let r = Root::new();
        r.file("ok", "");
        let h = r.host();
        let target = format!("/api/fs/list?path={}", r.path("").display());
        assert_eq!(get(&h, &target), get(&h, LIST))
    }
    #[test]
    fn slash() {
        let r = Root::new();
        r.file("ok", "");
        let h = r.host();
        assert_eq!(get(&h, &format!("{LIST}/")), get(&h, LIST))
    }
    #[test]
    fn file_instead() {
        let r = Root::new();
        r.file("text", "");
        assert_eq!(
            get(&r.host(), &format!("{LIST}/text")),
            json!({"entries":[],"error":"ENOTDIR"})
        )
    }
    #[test]
    fn missing() {
        let r = Root::new();
        assert_eq!(
            get(&r.host(), &format!("{LIST}/absent")),
            json!({"entries":[],"error":"ENOENT"})
        )
    }
    #[test]
    fn child_needs_grant() {
        let r = Root::new();
        r.dir("src");
        r.file("src/private", "abc");
        let h = r.host();
        assert_eq!(read(&h, &format!("{LIST}/src")), Err(403));
        assert!(read(&h, &format!("{STAT}/src/private")).is_err())
    }
    #[test]
    fn additional_grant() {
        let r = Root::new();
        let path = r.dir("src");
        r.file("src/app", "text");
        let mut h = r.host();
        h.capture(&path).unwrap();
        assert_eq!(names(&get(&h, &format!("{LIST}/src"))), ["app"]);
        assert_eq!(get(&h, &format!("{STAT}/src/app"))["size"], 4)
    }
    #[test]
    fn snapshot() {
        let r = Root::new();
        r.file("old", "");
        let h = r.host();
        r.file("new", "");
        assert_eq!(names(&get(&h, LIST)), ["old"]);
        assert_eq!(names(&get(&r.host(), LIST)), ["new", "old"])
    }
    #[test]
    fn refresh() {
        let r = Root::new();
        let old = r.file("old", "");
        let mut h = r.host();
        fs::remove_file(old).unwrap();
        r.file("new", "x");
        h.capture(&r.path("")).unwrap();
        assert_eq!(names(&get(&h, LIST)), ["new"]);
        assert_eq!(read(&h, &format!("{STAT}/old")), Err(404))
    }
    #[test]
    fn parent_not_granted() {
        let r = Root::new();
        assert_eq!(read(&r.host(), "/api/fs/list?path=~"), Err(403))
    }
    #[test]
    fn explicit_home() {
        let r = Root::new();
        let mut h = r.host();
        h.capture(&r.0).unwrap();
        assert_eq!(names(&get(&h, "/api/fs/list?path=~")), ["work"])
    }
    #[test]
    fn no_recursive_scan() {
        let r = Root::new();
        let p = r.dir("a/b");
        r.file("a/b/doc", "abc");
        let mut h = r.host();
        h.capture(&p).unwrap();
        assert_eq!(names(&get(&h, &format!("{LIST}/a/b"))), ["doc"]);
        assert!(read(&h, &format!("{LIST}/a")).is_err())
    }
    #[cfg(unix)]
    #[test]
    fn broken_link() {
        let r = Root::new();
        std::os::unix::fs::symlink("unavailable", r.path("broken")).unwrap();
        assert!(names(&get(&r.host(), LIST)).is_empty())
    }
    #[cfg(unix)]
    #[test]
    fn link_to_dir() {
        let r = Root::new();
        let path = r.dir("src");
        std::os::unix::fs::symlink(path, r.path("link")).unwrap();
        let mut h = r.host();
        assert_eq!(names(&get(&h, LIST)), ["src"]);
        assert_eq!(h.capture(&r.path("link")), Err(403))
    }
    #[cfg(unix)]
    #[test]
    fn link_to_file() {
        let r = Root::new();
        let p = r.file(".env", "secret");
        std::os::unix::fs::symlink(p, r.path("link")).unwrap();
        let h = r.host();
        assert!(names(&get(&h, LIST)).is_empty());
        assert_eq!(read(&h, &format!("{STAT}/link")), Err(404))
    }
    #[cfg(unix)]
    #[test]
    fn non_utf8() {
        use std::os::unix::ffi::OsStringExt;
        let r = Root::new();
        let path = r.path("").join(std::ffi::OsString::from_vec(vec![0xff]));
        assert_eq!(r.host().capture(&path), Err(403))
    }
}
mod metadata {
    use super::*;
    #[test]
    fn fields() {
        let r = Root::new();
        let path = r.file("text", "private");
        let v = get(&r.host(), &format!("{STAT}/text"));
        assert_eq!(v["path"], json!(path));
        assert_eq!(v["size"], 7);
        assert!(v["mtimeMs"].as_f64().unwrap() > 0.);
        assert_eq!(v.as_object().unwrap().len(), 4);
        assert!(!v.to_string().contains("private"))
    }
    #[test]
    fn empty_file() {
        let r = Root::new();
        r.file("empty", "");
        assert_eq!(get(&r.host(), &format!("{STAT}/empty"))["size"], 0)
    }
    #[test]
    fn byte_length() {
        let r = Root::new();
        r.file("text", "日本語");
        assert_eq!(get(&r.host(), &format!("{STAT}/text"))["size"], 9)
    }
    #[test]
    fn opaque_stamp() {
        let r = Root::new();
        r.file("text", "abc");
        let v = get(&r.host(), &format!("{STAT}/text"));
        let stamp = v["stamp"].as_str().unwrap();
        assert_eq!(stamp.len(), 32);
        assert!(stamp.bytes().all(|b| b.is_ascii_hexdigit()))
    }
    #[test]
    fn stable() {
        let r = Root::new();
        r.file("data", "abc");
        let path = format!("{STAT}/data");
        assert_eq!(get(&r.host(), &path), get(&r.host(), &path))
    }
    #[test]
    fn overwrite() {
        let r = Root::new();
        r.file("data", "abc");
        let path = format!("{STAT}/data");
        let old = get(&r.host(), &path);
        r.file("data", "abcd");
        let new = get(&r.host(), &path);
        assert_ne!(old["stamp"], new["stamp"]);
        assert_eq!(new["size"], 4)
    }
    #[cfg(unix)]
    #[test]
    fn replacement() {
        let r = Root::new();
        let first = r.file("data", "abc");
        let path = format!("{STAT}/data");
        let old = get(&r.host(), &path);
        let new = r.file("new", "xyz");
        fs::rename(new, first).unwrap();
        assert_ne!(old["stamp"], get(&r.host(), &path)["stamp"])
    }
    #[test]
    fn path_bound() {
        let r = Root::new();
        let a = r.file("a", "abc");
        fs::hard_link(a, r.path("b")).unwrap();
        let h = r.host();
        assert_ne!(
            get(&h, &format!("{STAT}/a"))["stamp"],
            get(&h, &format!("{STAT}/b"))["stamp"]
        )
    }
    #[test]
    fn no_io_after_capture() {
        let r = Root::new();
        let file = r.file("data", "abc");
        let h = r.host();
        fs::remove_file(file).unwrap();
        assert_eq!(get(&h, &format!("{STAT}/data"))["size"], 3)
    }
    #[test]
    fn directory() {
        let r = Root::new();
        r.dir("src");
        assert_eq!(read(&r.host(), &format!("{STAT}/src")), Err(404))
    }
    #[test]
    fn missing() {
        let r = Root::new();
        assert_eq!(read(&r.host(), &format!("{STAT}/missing")), Err(404))
    }
    #[test]
    fn authorized_session() {
        let r = Root::new();
        r.file("file", "abc");
        let mut h = r.host();
        h.allow_session("a").unwrap();
        assert_eq!(get(&h, &format!("{STAT}/file&session_id=a"))["size"], 3)
    }
    #[test]
    fn unknown_session() {
        let r = Root::new();
        r.file("file", "abc");
        let mut h = r.host();
        h.allow_session("a").unwrap();
        assert_eq!(read(&h, &format!("{STAT}/file&session_id=b")), Err(403))
    }
    #[test]
    fn invalid_grant() {
        let r = Root::new();
        let mut h = r.host();
        for id in ["", " a", "a\nb", "a ", &"x".repeat(513)] {
            assert_eq!(h.allow_session(id), Err(400))
        }
    }
}

mod git {
    use super::*;
    #[test]
    fn default() {
        let r = Root::new();
        assert_eq!(
            get(&r.host(), CWD),
            json!({"cwd":r.0.join("work"),"branch":"feature/docs"})
        )
    }
    #[test]
    fn detached() {
        let r = Root::new();
        let h = WorkspaceFiles::new("default", &r.0, &r.0.join("work"), None).unwrap();
        assert_eq!(get(&h, CWD), json!({"cwd":r.0.join("work"),"branch":null}))
    }
    #[test]
    fn plain() {
        let r = Root::new();
        assert_eq!(get(&r.host(), GIT), json!({"root":null}))
    }
    #[test]
    fn repository() {
        let r = Root::new();
        r.dir(".git");
        assert_eq!(get(&r.host(), GIT), json!({"root":r.0.join("work")}))
    }
    #[test]
    fn worktree_marker() {
        let r = Root::new();
        r.file(".git", "gitdir: ../outside");
        let h = r.host();
        assert_eq!(get(&h, GIT)["root"], json!(r.0.join("work")));
        assert!(names(&get(&h, LIST)).is_empty())
    }
    #[test]
    fn file() {
        let r = Root::new();
        r.dir(".git");
        r.file("doc", "data");
        assert_eq!(
            get(&r.host(), &format!("{GIT}/doc"))["root"],
            json!(r.0.join("work"))
        )
    }
    #[test]
    fn parent() {
        let r = Root::new();
        r.dir(".git");
        let src = r.dir("src");
        let mut h = r.host();
        h.capture(&src).unwrap();
        assert_eq!(
            get(&h, &format!("{GIT}/src"))["root"],
            json!(r.0.join("work"))
        )
    }
    #[test]
    fn file_below() {
        let r = Root::new();
        r.dir(".git");
        let src = r.dir("src");
        r.file("src/main.rs", "");
        let mut h = r.host();
        h.capture(&src).unwrap();
        assert_eq!(
            get(&h, &format!("{GIT}/src/main.rs"))["root"],
            json!(r.0.join("work"))
        )
    }
    #[test]
    fn nearest() {
        let r = Root::new();
        r.dir(".git");
        let src = r.dir("src");
        r.dir("src/.git");
        let mut h = r.host();
        h.capture(&src).unwrap();
        assert_eq!(get(&h, &format!("{GIT}/src"))["root"], json!(src))
    }
    #[test]
    fn gap() {
        let r = Root::new();
        r.dir(".git");
        let src = r.dir("pkg/src");
        let mut h = r.host();
        h.capture(&src).unwrap();
        assert_eq!(get(&h, &format!("{GIT}/pkg/src")), json!({"root":null}))
    }
    #[test]
    fn no_ancestor_probe() {
        let r = Root::new();
        fs::create_dir(r.0.join(".git")).unwrap();
        assert_eq!(get(&r.host(), GIT), json!({"root":null}))
    }
    #[test]
    fn no_branch_guess() {
        let r = Root::new();
        r.dir(".git");
        r.file(".git/HEAD", "ref: refs/heads/other");
        assert_eq!(get(&r.host(), CWD)["branch"], "feature/docs")
    }
    #[test]
    fn unregistered() {
        let r = Root::new();
        r.dir("other/.git");
        assert_eq!(read(&r.host(), &format!("{GIT}/other")), Err(403))
    }
    #[test]
    fn bad_branch() {
        let r = Root::new();
        for b in ["", "bad\nbranch", &"a".repeat(1025)] {
            assert!(matches!(
                WorkspaceFiles::new("default", &r.0, &r.0.join("work"), Some(b)),
                Err(400)
            ))
        }
    }
    #[cfg(unix)]
    #[test]
    fn linked_marker() {
        let r = Root::new();
        let dir = r.dir("remote");
        std::os::unix::fs::symlink(dir, r.path(".git")).unwrap();
        assert_eq!(get(&r.host(), GIT), json!({"root":null}))
    }
}
mod guards {
    use super::*;
    fn reject_name(name: &str) {
        let r = Root::new();
        r.file(name, "private");
        let h = r.host();
        assert!(names(&get(&h, LIST)).is_empty());
        for prefix in [STAT, LIST, GIT] {
            assert_eq!(read(&h, &format!("{prefix}/{name}")), Err(403), "{prefix}")
        }
    }
    macro_rules! concealed {
    ($($case:ident => $file:literal),+$(,)?) => {
        $(
            #[test]
            fn $case() {
                reject_name($file)
            }
        )+
    }
}
    concealed! {
        auth=>"Auth.JSON",
        auth_lock=>"auth.lock",
        token=>"proxy_token",
        vault=>"vault.json.enc",
        vault_key=>"vault.key",
        env=>".env",
        env_local=>".Env.Local",
        envrc=>".envrc",
        op=>".op.env",
        config=>"config.yaml",
        google=>"google_token.json",
        oauth=>"google_oauth.json",
        oauth_pending=>"google_oauth_pending.json",
        google_secret=>"google_client_secret.json",
        upstream=>".anthropic_oauth.json",
        credentials=>"credentials",
        sidecar=>"photon-sidecar.json",
        cache=>"op_cache.json",
        encrypted_cache=>"bws_cache.enc.json",
        webhook=>"webhook_subscriptions.json",
        netrc=>".netrc",
        git=>".git-credentials",
        npm=>".npmrc",
        rsa=>"id_rsa",
        ssh=>"id_ed25519",
        postgres=>".pgpass",
        state=>"state.db",
        sqlite_wal=>"state.db-wal",
        sqlite_shm=>"state.db-shm",
        private_key=>"private.pem",
        shell=>".zshrc",
    }
    #[test]
    fn denies_tree() {
        let r = Root::new();
        let mut h = r.host();
        for dir in [
            ".ssh",
            ".AWS",
            ".gnupg",
            ".config/gh",
            ".config/gcloud",
            ".kube",
            ".codex",
            ".docker",
            ".azure",
            "pairing",
            "mcp-tokens",
            "platforms/whatsapp/session",
            "matrix/store",
            "backend_migration",
        ] {
            let path = r.dir(dir);
            assert_eq!(h.capture(&path), Err(403), "{dir}");
            assert_eq!(read(&h, &format!("{STAT}/{dir}/token")), Err(403), "{dir}")
        }
    }
    #[test]
    fn sequence_boundary() {
        let r = Root::new();
        let dir = r.dir("session");
        let gh = r.dir(".config/gh-pages");
        let mut h = r.host();
        h.capture(&dir).unwrap();
        h.capture(&gh).unwrap();
        assert_eq!(get(&h, &format!("{LIST}/session")), json!({"entries":[]}));
        assert_eq!(
            get(&h, &format!("{LIST}/.config/gh-pages")),
            json!({"entries":[]})
        )
    }
    #[test]
    fn no_partial_basename() {
        let r = Root::new();
        r.file("oauth.json", "");
        r.file("auth.json.example", "");
        r.file("mycredentials", "");
        assert_eq!(
            names(&get(&r.host(), LIST)),
            ["auth.json.example", "mycredentials", "oauth.json"]
        )
    }
    #[test]
    fn root() {
        let r = Root::new();
        let mut h = r.host();
        assert_eq!(h.capture(Path::new("/")), Err(403))
    }
    #[test]
    fn relative() {
        let r = Root::new();
        assert_eq!(read(&r.host(), "/api/fs/list?path=work"), Err(400))
    }
    #[test]
    fn no_path() {
        let r = Root::new();
        let h = r.host();
        for path in ["list", "git-root", "stat"] {
            assert_eq!(read(&h, &format!("/api/fs/{path}")), Err(422))
        }
    }
    #[test]
    fn traversal() {
        let r = Root::new();
        let h = r.host();
        for path in [
            "../work",
            "%2e%2e/work",
            "%2E%2E%2Fwork",
            "../other",
            "dir/../../work",
        ] {
            assert_eq!(read(&h, &format!("{LIST}/{path}")), Err(403))
        }
    }
    #[test]
    fn absolute_unregistered() {
        let r = Root::new();
        let other = Root::new();
        other.file("hidden", "secret");
        assert_eq!(
            read(
                &r.host(),
                &format!("/api/fs/list?path={}", other.path("").display())
            ),
            Err(403)
        )
    }
    #[test]
    fn blocked_system_paths() {
        let r = Root::new();
        let h = r.host();
        for path in ["/dev", "/proc", "/sys", "//server/share"] {
            assert!(read(&h, &format!("/api/fs/list?path={path}")).is_err())
        }
    }
    #[test]
    fn file_capture() {
        let r = Root::new();
        let p = r.file("doc", "abc");
        assert_eq!(r.host().capture(&p), Err(403))
    }
    #[test]
    fn missing_capture() {
        let r = Root::new();
        assert_eq!(r.host().capture(&r.path("absent")), Err(404))
    }
    #[test]
    fn invalid_profile() {
        let r = Root::new();
        for p in ["", "all", " work", "work ", "a\nb"] {
            assert!(matches!(
                WorkspaceFiles::new(p, &r.0, &r.path(""), None),
                Err(400)
            ))
        }
    }
    #[test]
    fn outside_operations() {
        let r = Root::new();
        r.file("doc", "abc");
        let h = r.host();
        for op in ["read-text", "read-data-url", "download"] {
            assert!(read(&h, &format!("/api/fs/{op}?path=~/work/doc")).is_err())
        }
    }
    #[test]
    fn bound_profile() {
        let r = Root::new();
        let h = r.host();
        for prefix in [STAT, LIST, GIT] {
            assert_eq!(read(&h, &format!("{prefix}&profile=other")), Err(403))
        }
    }
    #[cfg(unix)]
    #[test]
    fn symlink_parent() {
        let r = Root::new();
        let dir = r.dir("real");
        r.dir("real/sub");
        std::os::unix::fs::symlink(dir, r.path("alias")).unwrap();
        assert_eq!(r.host().capture(&r.path("alias/sub")), Err(403))
    }
}
