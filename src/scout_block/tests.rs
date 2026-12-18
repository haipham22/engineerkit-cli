use super::*;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use serde_json::json;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("ek-scoutblock-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        fs::create_dir_all(&p).unwrap();
        TempDir(fs::canonicalize(&p).unwrap())
    }
    fn write(&self, rel: &str, body: &str) -> PathBuf {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, body).unwrap();
        p
    }
    fn dir(&self, rel: &str) -> PathBuf {
        let p = self.0.join(rel);
        fs::create_dir_all(&p).unwrap();
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

/// Saves env vars on first touch and restores them on drop. Hold TEST_ENV_LOCK while alive.
struct EnvGuard(Vec<(String, Option<std::ffi::OsString>)>);

impl EnvGuard {
    fn set(&mut self, key: &str, val: Option<&str>) {
        if !self.0.iter().any(|(k, _)| k == key) { self.0.push((key.to_string(), std::env::var_os(key))); }
        match val { Some(v) => std::env::set_var(key, v), None => std::env::remove_var(key) }
    }
}

impl Drop for EnvGuard {
    fn drop(&mut self) {
        for (k, v) in self.0.drain(..).rev() {
            match v { Some(v) => std::env::set_var(&k, v), None => std::env::remove_var(&k) }
        }
    }
}

fn event(tool_input: Value, root: &Path) -> NormalizedEvent {
    NormalizedEvent {
        runtime: Runtime::Claude,
        hook_event: "PreToolUse".into(),
        session_id: String::new(),
        transcript_path: String::new(),
        cwd: root.to_path_buf(),
        plugin_root: root.to_path_buf(),
        artifact_dir: String::new(),
        invocation_num: None,
        tool_name: "Bash".into(),
        tool_input: tool_input.clone(),
        raw_args: tool_input,
    }
}

fn on() -> Value { json!({}) }

#[test]
fn allowed_build_and_tool_commands() {
    for c in ["npm run build", "pnpm test", "FOO=1 npm test", "sudo cargo build", "env A=1 cargo test", "./gradlew build",
              ".venv/bin/python x.py", "python3 -m venv .venv", "uv venv", "virtualenv env", "mise exec node@20 -- npm test"] {
        assert!(is_allowed_command(c), "{c}");
    }
    for c in ["cat dist/x", "ls node_modules", "rm -rf build"] {
        assert!(!is_allowed_command(c), "{c}");
    }
}

#[test]
fn high_level_paths() {
    for p in ["", ".", "./", "foo", "foo/", "/repo/worktrees/x", "/home/u/proj", "/home/u/proj/src"] {
        assert!(is_high_level_path(p), "{p}");
    }
    for p in ["/home/u/proj/src/", "src/components", r"a\src\x", "a/lib/b"] {
        assert!(!is_high_level_path(p), "{p}");
    }
}

#[test]
fn broad_pattern_detection() {
    let msg = detect_broad_pattern(&json!({"pattern": "**/*.ts"})).unwrap();
    assert!(msg.contains("BROAD PATTERN: Pattern '**/*.ts' is too broad for project root"), "{msg}");
    // NOTE: ext_re requires the pattern to start with "*." so "**/*.ts" yields no extension and the
    // suggestions are generic ("src/**/*") rather than "src/**/*.ts".
    assert!(msg.contains("    - src/**/*\n    - lib/**/*\n    - app/**/*\n    - apps/**/*\n"), "{msg}");
    let msg = detect_broad_pattern(&json!({"pattern": "*.ts"})).unwrap();
    // NOTE: for ts/js the src suggestion is inserted on top of a list that already starts with src,
    // so "src/**/*.ts" is suggested twice and one of the 4 slots is wasted.
    assert!(msg.contains("    - src/**/*.ts\n    - src/**/*.ts\n    - lib/**/*.ts\n    - app/**/*.ts\n"), "{msg}");
    let msg = detect_broad_pattern(&json!({"pattern": "*.rs", "path": "proj"})).unwrap();
    assert!(msg.contains("too broad for proj") && msg.contains("    - src/**/*.rs\n    - lib/**/*.rs"), "{msg}");
    let msg = detect_broad_pattern(&json!({"pattern": "**"})).unwrap();
    assert!(msg.contains("    - src/**/*\n"), "{msg}");
    assert!(detect_broad_pattern(&json!({"pattern": "**/*.py", "path": "app/src/"})).is_none(), "specific path");
    assert!(detect_broad_pattern(&json!({"pattern": "src/**/*.ts"})).is_none(), "specific first segment");
    assert!(detect_broad_pattern(&json!({"pattern": "foo*"})).is_none());
    assert!(detect_broad_pattern(&json!({"pattern": ""})).is_none());
    assert!(detect_broad_pattern(&json!({"path": "x"})).is_none());
}

#[test]
fn heredoc_bodies_are_stripped() {
    assert_eq!(strip_heredocs("cat <<'EOF'\ndist/secret\nEOF\necho done"), "cat <<'EOF'\necho done");
    // NOTE: with a quoted delimiter followed by more args, trim_matches only strips the leading quote,
    // so the delimiter becomes "EOF'" and never matches: every line after the heredoc is dropped from
    // scout checks (paths there are not inspected).
    assert_eq!(strip_heredocs("cat <<'EOF' > f\ndist/secret\nEOF\ncat dist/x"), "cat <<'EOF' > f");
    assert_eq!(strip_heredocs("cat <<-  END\n x\n  END\nls"), "cat <<-  END\nls");
    assert_eq!(strip_heredocs("a << \nb"), "a << \nb", "no delimiter word");
    assert_eq!(strip_heredocs("plain"), "plain");
}

#[test]
fn extract_cmd_paths_filters_tokens() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut env = EnvGuard(Vec::new());
    env.set("HOME", Some("/home/tester"));
    let got = extract_cmd_paths("cat ./src/a.rs ~/x/y $VAR -n node_modules dist/a, (build) README 'q/w'");
    assert_eq!(got, vec!["./src/a.rs", "/home/tester/x/y", "node_modules", "dist/a", "build", "q/w"]);
}

#[test]
fn shell_exec_unwrap() {
    assert_eq!(unwrap_shell_exec("bash -c 'cat dist/x'".into()), "cat dist/x");
    assert_eq!(unwrap_shell_exec("eval \"ls build\"".into()), "ls build");
    assert_eq!(unwrap_shell_exec("echo hi".into()), "echo hi");
}

#[test]
fn allowed_subcommands_are_dropped() {
    assert_eq!(drop_allowed_subcommands("npm test && cargo build".into()), None);
    assert_eq!(drop_allowed_subcommands("npm test && cat dist/x; ls build".into()).as_deref(), Some("cat dist/x ; ls build"));
    assert_eq!(drop_allowed_subcommands("cat a || cat b".into()).as_deref(), Some("cat a || cat b"));
    assert_eq!(drop_allowed_subcommands(String::new()).as_deref(), Some(""));
}

#[test]
fn blocked_message_format() {
    let m = blocked_message("dist/a.js", "dist");
    assert!(m.contains("BLOCKED: Access to 'dist/a.js' denied") && m.contains("Pattern:  dist") && m.contains("    !dist\n"), "{m}");
}

#[test]
fn evaluate_scout_block_paths_and_commands() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut env = EnvGuard(Vec::new());
    env.set("HOME", Some("/home/tester"));
    let t = TempDir::new("eval");
    let r = &t.0;
    let m = evaluate_scout_block(&event(json!({"file_path": "dist/app.js"}), r), &on()).unwrap();
    assert!(m.contains("BLOCKED: Access to 'dist/app.js' denied"), "{m}");
    assert!(evaluate_scout_block(&event(json!({"file_path": "src/app.rs"}), r), &on()).is_none());
    assert!(evaluate_scout_block(&event(json!({}), r), &on()).is_none(), "no paths");
    let m = evaluate_scout_block(&event(json!({"command": "cat node_modules/x/index.js"}), r), &on()).unwrap();
    assert!(m.contains("'node_modules/x/index.js'"), "{m}");
    let m = evaluate_scout_block(&event(json!({"command": "bash -c 'ls .git/hooks'"}), r), &on()).unwrap();
    assert!(m.contains("Pattern:  .git"), "{m}");
    let m = evaluate_scout_block(&event(json!({"command": "npm test && cat build/out.txt"}), r), &on()).unwrap();
    assert!(m.contains("'build/out.txt'"), "{m}");
    assert!(evaluate_scout_block(&event(json!({"command": "npm run build && cargo build"}), r), &on()).is_none());
    assert!(evaluate_scout_block(&event(json!({"command": "cat <<EOF\nnode_modules\nEOF"}), r), &on()).is_none(), "heredoc body ignored");
    let m = evaluate_scout_block(&event(json!({"pattern": "**/*.js"}), r), &on()).unwrap();
    assert!(m.contains("BROAD PATTERN"), "{m}");
    let off = json!({"hooks": {"scout-block": false}});
    assert!(evaluate_scout_block(&event(json!({"file_path": "dist/app.js"}), r), &off).is_none());
}

#[test]
fn evaluate_scout_block_uses_project_ekignore() {
    let _l = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let t = TempDir::new("ign");
    t.dir(".git");
    t.write(".claude/.ekignore", "secrets\n!dist/keep.js\n");
    let r = &t.0;
    assert!(evaluate_scout_block(&event(json!({"path": "secrets/a"}), r), &on()).is_some());
    assert!(evaluate_scout_block(&event(json!({"path": "dist/keep.js"}), r), &on()).is_none());
}
