use super::*;
use serde_json::json;
use std::ffi::{OsStr, OsString};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

/// Unique, self-cleaning temp dir for one test.
struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let p = env::temp_dir().join(format!("ek-test-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        TempDir(fs::canonicalize(&p).unwrap())
    }
    fn path(&self) -> &Path { &self.0 }
}
impl Drop for TempDir {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

/// Sets env vars and restores previous values on drop. Hold TEST_ENV_LOCK while alive.
#[derive(Default)]
struct EnvGuard(Vec<(&'static str, Option<OsString>)>);
impl EnvGuard {
    fn remember(&mut self, k: &'static str) {
        if !self.0.iter().any(|(n, _)| *n == k) { self.0.push((k, env::var_os(k))); }
    }
    fn set(&mut self, k: &'static str, v: impl AsRef<OsStr>) { self.remember(k); env::set_var(k, v); }
    fn unset(&mut self, k: &'static str) { self.remember(k); env::remove_var(k); }
}
impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (k, v) in self.0.drain(..).rev() {
            match v { Some(val) => env::set_var(k, val), None => env::remove_var(k) }
        }
    }
}

fn lock() -> std::sync::MutexGuard<'static, ()> {
    crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// Env with every root-discovery source cleared.
fn clean_env(home: &Path) -> EnvGuard {
    let mut g = EnvGuard::default();
    g.unset("EK_FS_ROOTS");
    g.unset("MCP_TOOL_HUB_CONFIG");
    g.unset("PLUGIN_DATA");
    g.set("HOME", home);
    g
}

#[test]
fn archive_and_binary_extensions() {
    for p in ["a.tar.gz", "B.TAR.BZ2", "c.tar.xz", "d.zip", "e.JAR", "f.whl", "g.tgz"] {
        assert!(is_archive_path(p), "{p}");
    }
    assert!(!is_archive_path("a.gz"));
    assert!(!is_archive_path("notes.txt"));
    assert!(has_binary_ext("IMG.PNG"));
    assert!(has_binary_ext("font.woff2"));
    assert!(!has_binary_ext("main.rs"));
}

#[test]
fn realpath_soft_existing_and_missing_paths() {
    let tmp = TempDir::new("fsp-real");
    let root = tmp.path();
    fs::create_dir_all(root.join("sub")).unwrap();
    assert_eq!(realpath_soft(&root.join("sub")), root.join("sub"));
    assert_eq!(realpath_soft(&root.join("sub/missing/leaf.txt")), root.join("sub/missing/leaf.txt"));
    assert_eq!(realpath_soft(&root.join("sub/./x/../y.txt")), root.join("sub/y.txt"));
    let abs = Path::new("/ek-nonexistent-root-xyz/a/b");
    assert_eq!(realpath_soft(abs), PathBuf::from("/ek-nonexistent-root-xyz/a/b"));
    let rel = Path::new("ek-nonexistent-rel-xyz/q");
    // No ancestor of a relative missing path canonicalizes ("" fails), so the normalized input comes back.
    assert_eq!(realpath_soft(rel), rel.to_path_buf());
}

#[test]
fn is_under_matches_prefix_components() {
    assert!(is_under(Path::new("/a/b"), Path::new("/a/b")));
    assert!(is_under(Path::new("/a/b/c"), Path::new("/a/b")));
    assert!(!is_under(Path::new("/a/bc"), Path::new("/a/b")));
}

#[test]
fn short_and_display_paths() {
    let tmp = TempDir::new("fsp-short");
    let root = tmp.path().to_path_buf();
    fs::create_dir_all(root.join("src")).unwrap();
    let roots = vec![PathBuf::from("/ek-other-root"), root.clone()];
    assert_eq!(short_fs_path(&root.to_string_lossy(), &roots), ".");
    assert_eq!(short_fs_path(&root.join("src/a.rs").to_string_lossy(), &roots), "src/a.rs");
    assert_eq!(short_fs_path("/ek-elsewhere/x.rs", &roots), "/ek-elsewhere/x.rs");

    assert_eq!(cli_display_path(&root.join("src/a.rs").to_string_lossy(), &root), "src/a.rs");
    assert_eq!(cli_display_path("/ek-elsewhere/./x.rs", &root), "/ek-elsewhere/x.rs");
}

#[test]
fn resolve_in_roots_filters() {
    let _l = lock();
    let tmp = TempDir::new("fsp-resolve");
    let root = tmp.path().to_path_buf();
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join(".gemini")).unwrap();
    let roots = vec![root.clone()];
    let mut g = EnvGuard::default();
    g.set("HOME", &root);
    for bad in ["", "-", "*.rs", "a?", "[ab]"] {
        assert_eq!(resolve_in_roots(bad, &root, &roots), None, "{bad}");
    }
    let want = root.join("src/a.rs").to_string_lossy().into_owned();
    assert_eq!(resolve_in_roots("src/a.rs", &root, &roots).as_deref(), Some(want.as_str()));
    assert_eq!(resolve_in_roots(&want, Path::new("/"), &roots).as_deref(), Some(want.as_str()));
    assert_eq!(resolve_in_roots("~/src/a.rs", Path::new("/"), &roots).as_deref(), Some(want.as_str()));
    assert_eq!(resolve_in_roots(".gemini/x", &root, &roots), None);
    assert_eq!(resolve_in_roots("/ek-outside/x", &root, &roots), None);
}

#[test]
fn discover_roots_from_env() {
    let _l = lock();
    let tmp = TempDir::new("fsp-env");
    let (a, b) = (tmp.path().join("a"), tmp.path().join("b"));
    fs::create_dir_all(&a).unwrap();
    fs::create_dir_all(&b).unwrap();
    fs::write(tmp.path().join("file"), "x").unwrap();
    let mut g = clean_env(tmp.path());
    let joined = format!("{}: {}::{}:/ek-missing-dir:{}:~/b", a.display(), b.display(), a.display(), tmp.path().join("file").display());
    g.set("EK_FS_ROOTS", joined);
    assert_eq!(discover_filesystem_roots(), vec![a.clone(), b.clone()]);

    // Env with no usable entries falls through to config files (none here).
    g.set("EK_FS_ROOTS", "/ek-missing-dir");
    assert!(discover_filesystem_roots().is_empty());
}

#[test]
fn discover_roots_from_hub_configs() {
    let _l = lock();
    let tmp = TempDir::new("fsp-cfg");
    let home = tmp.path();
    let (r1, r2, r3) = (home.join("r1"), home.join("r2"), home.join("r3"));
    for d in [&r1, &r2, &r3, &home.join(".gemini"), &home.join(".claude")] {
        fs::create_dir_all(d).unwrap();
    }
    let mut g = clean_env(home);

    // Explicit override with top-level filesystemRoots.
    let ovr = home.join("override.json");
    fs::write(&ovr, json!({"filesystemRoots": [r1.to_string_lossy(), 5, "~/r2"]}).to_string()).unwrap();
    g.set("MCP_TOOL_HUB_CONFIG", &ovr);
    assert_eq!(discover_filesystem_roots(), vec![r1.clone(), r2.clone()]);

    // mcpServers.filesystem.roots
    fs::write(&ovr, json!({"mcpServers": {"filesystem": {"roots": [r3.to_string_lossy()]}}}).to_string()).unwrap();
    assert_eq!(discover_filesystem_roots(), vec![r3.clone()]);

    // mcpServers.filesystem.args skips flags and non-path tokens.
    fs::write(&ovr, json!({"mcpServers": {"filesystem": {"roots": [], "args": ["-y", "@pkg/server", r1.to_string_lossy(), "~/r2"]}}}).to_string()).unwrap();
    assert_eq!(discover_filesystem_roots(), vec![r1.clone(), r2.clone()]);

    // Invalid override JSON falls through to ~/.gemini then ~/.claude.
    fs::write(&ovr, "{oops").unwrap();
    fs::write(home.join(".claude/mcp-tool-hub-servers.json"), json!({"filesystemRoots": [r3.to_string_lossy()]}).to_string()).unwrap();
    assert_eq!(discover_filesystem_roots(), vec![r3.clone()]);
    fs::write(home.join(".gemini/mcp-tool-hub-servers.json"), json!({"filesystemRoots": [r2.to_string_lossy()]}).to_string()).unwrap();
    assert_eq!(discover_filesystem_roots(), vec![r2.clone()]);

    // Config without a filesystem server yields nothing from that file.
    fs::write(home.join(".gemini/mcp-tool-hub-servers.json"), json!({"mcpServers": {}}).to_string()).unwrap();
    assert_eq!(discover_filesystem_roots(), vec![r3.clone()]);
}

#[test]
fn hub_config_override_skips_missing_plugin_data_default() {
    let _l = lock();
    let tmp = TempDir::new("fsp-pd");
    let mut g = clean_env(tmp.path());
    assert_eq!(hub_config_override(), None);
    g.set("MCP_TOOL_HUB_CONFIG", "");
    assert_eq!(hub_config_override(), None);

    let pd = tmp.path().join("pd");
    let default_cfg = pd.join("mcp-tool-hub-servers.json");
    g.set("PLUGIN_DATA", &pd);
    g.set("MCP_TOOL_HUB_CONFIG", &default_cfg);
    assert_eq!(hub_config_override(), None, "default PLUGIN_DATA path that does not exist is skipped");
    fs::create_dir_all(&pd).unwrap();
    fs::write(&default_cfg, "{}").unwrap();
    assert_eq!(hub_config_override(), Some(default_cfg.clone()));
    g.set("MCP_TOOL_HUB_CONFIG", "/ek-custom.json");
    assert_eq!(hub_config_override(), Some(PathBuf::from("/ek-custom.json")));
    g.set("PLUGIN_DATA", "");
    g.set("MCP_TOOL_HUB_CONFIG", &default_cfg);
    assert_eq!(hub_config_override(), Some(default_cfg));
}

#[test]
fn expand_home_and_home_dir() {
    let _l = lock();
    let mut g = EnvGuard::default();
    g.set("HOME", "/ek-home");
    assert_eq!(home_dir(), PathBuf::from("/ek-home"));
    assert_eq!(expand_home("~/x/y"), PathBuf::from("/ek-home/x/y"));
    assert_eq!(expand_home("/abs"), PathBuf::from("/abs"));
    g.unset("HOME");
    g.set("USERPROFILE", "/ek-up");
    assert_eq!(home_dir(), PathBuf::from("/ek-up"));
    g.unset("USERPROFILE");
    assert_eq!(home_dir(), env::temp_dir());
}
