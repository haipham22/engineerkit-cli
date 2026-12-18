use super::*;
use crate::tests::{hook_events, unique, EnvGuard, TempDir};

fn git(dir: &Path, args: &[&str]) {
    let out = Command::new("git")
        .args(["-c", "user.name=ek-test", "-c", "user.email=ek@test.invalid", "-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("spawn git");
    assert!(out.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// work/ is a clone-like repo whose origin is a local bare repo carrying tags.
/// Returns (guard, temp dir, work dir) with cwd = work and global git config neutralised.
fn repo_fixture(tag: &str, tags: &[&str]) -> (EnvGuard, TempDir, PathBuf) {
    let td = TempDir::new(tag);
    let mut g = EnvGuard::new();
    g.hermetic(&td)
        .set("EK_CONFIG_GLOBAL", td.join("no-global.json"))
        .set("GIT_CONFIG_GLOBAL", "/dev/null")
        .set("GIT_CONFIG_NOSYSTEM", "1")
        .set("GIT_CEILING_DIRECTORIES", td.path());
    let bare = td.mkdir("remote.git");
    git(&bare, &["init", "-q", "--bare"]);
    let work = td.mkdir("work");
    git(&work, &["init", "-q"]);
    git(&work, &["commit", "-q", "--allow-empty", "-m", "init"]);
    for t in tags {
        if let Some(annotated) = t.strip_prefix('@') {
            git(&work, &["tag", "-a", annotated, "-m", "annotated"]);
        } else {
            git(&work, &["tag", t]);
        }
    }
    git(&work, &["remote", "add", "origin", &bare.to_string_lossy()]);
    git(&work, &["push", "-q", "origin", "--tags"]);
    g.chdir(&work);
    (g, td, work)
}

#[test]
fn local_version_candidate_order() {
    let td = TempDir::new("localver");
    let mut g = EnvGuard::new();
    g.hermetic(&td);
    let cwd = td.mkdir("cwd");
    g.chdir(&cwd);
    let plugin = td.mkdir("plugin");
    assert_eq!(local_version(&plugin), None);
    td.write("plugin/plugin.json", r#"{"version": "0.0.3"}"#);
    assert_eq!(local_version(&plugin).as_deref(), Some("0.0.3"));
    td.write("plugin/.antigravity-plugin/plugin.json", r#"{"version": "0.0.2"}"#);
    assert_eq!(local_version(&plugin).as_deref(), Some("0.0.2"));
    td.write("plugin/.claude-plugin/plugin.json", r#"{"version": ""}"#);
    assert_eq!(local_version(&plugin).as_deref(), Some("0.0.2"), "empty version skipped");
    td.write("plugin/.claude-plugin/plugin.json", r#"{"version": "0.0.1"}"#);
    assert_eq!(local_version(&plugin).as_deref(), Some("0.0.1"));
    td.write("cwd/package.json", "{broken");
    assert_eq!(local_version(&plugin).as_deref(), Some("0.0.1"), "invalid json skipped");
    td.write("cwd/package.json", r#"{"name": "x", "version": "9.9.9"}"#);
    assert_eq!(local_version(&plugin).as_deref(), Some("9.9.9"), "cwd package.json wins");
}

#[test]
fn latest_remote_tag_disabled_by_nonexistent_global_config() {
    let td = TempDir::new("remote-off");
    let mut g = EnvGuard::new();
    g.hermetic(&td); // EK_CONFIG_GLOBAL=/nonexistent/...
    assert_eq!(latest_remote_tag(), None);
}

#[test]
fn latest_remote_tag_picks_highest_semver() {
    let (_g, _td, _work) = repo_fixture("remote-tags", &["v0.2.0", "@v0.10.0", "v0.9.9", "vfoo", "v1.2", "release-3"]);
    assert_eq!(latest_remote_tag().as_deref(), Some("v0.10.0"));
}

#[test]
fn latest_remote_tag_none_without_semver_tags_or_origin() {
    let (mut g, td, work) = repo_fixture("remote-none", &["nightly"]);
    assert_eq!(latest_remote_tag(), None, "no semver tags");
    git(&work, &["remote", "remove", "origin"]);
    assert_eq!(latest_remote_tag(), None, "ls-remote fails without origin");
    let plain = td.mkdir("plain");
    g.chdir(&plain);
    assert_eq!(latest_remote_tag(), None, "not a git repo");
}

fn plugin_with_version(td: &TempDir, v: &str) -> PathBuf {
    td.write("plugin/.claude-plugin/plugin.json", &json!({"version": v}).to_string());
    td.join("plugin")
}

#[test]
fn check_update_notice_compares_versions() {
    let (mut g, td, work) = repo_fixture("notice", &["v0.2.0", "v0.10.0"]);
    let plugin = plugin_with_version(&td, "0.1.0");
    g.set("CLAUDE_PLUGIN_ROOT", &plugin);
    let claude = adapter::normalize_event(&json!({"session_id": "s", "cwd": work.to_string_lossy()}));
    assert_eq!(
        check_update_notice(&claude).as_deref(),
        Some("[EngineerKit] EngineerKit update available: v0.10.0 (installed 0.1.0). Update with /plugin marketplace update engineerkit.")
    );
    let agy = adapter::normalize_event(&json!({"conversationId": "s", "workspacePaths": [work.to_string_lossy()]}));
    assert!(check_update_notice(&agy).unwrap().ends_with("Update with /plugin."));
    plugin_with_version(&td, "v0.10.0");
    assert_eq!(check_update_notice(&claude), None, "up to date");
    plugin_with_version(&td, "dev");
    assert_eq!(check_update_notice(&claude), None, "unparsable local version");
    fs::remove_file(td.join("plugin/.claude-plugin/plugin.json")).unwrap();
    assert_eq!(check_update_notice(&claude), None, "no local version");
}

#[test]
fn run_check_update_all_outcomes_exit_zero() {
    let (mut g, td, work) = repo_fixture("run-check", &["v0.10.0", "vbad"]);
    let sid = unique("run-check");
    let plugin = plugin_with_version(&td, "0.1.0");
    g.set("CLAUDE_PLUGIN_ROOT", &plugin);
    let claude = json!({"session_id": sid, "cwd": work.to_string_lossy()});
    let agy = json!({"conversationId": sid, "workspacePaths": [work.to_string_lossy()]});
    let t0 = Instant::now();
    // update available: cli, claude hook, antigravity hook (inject recorded)
    assert_eq!(run_check_update(&Value::Null, false, t0), 0);
    assert_eq!(run_check_update(&claude, true, t0), 0);
    assert_eq!(run_check_update(&agy, true, t0), 0);
    // up to date
    plugin_with_version(&td, "0.10.0");
    for (p, hook) in [(&Value::Null, false), (&claude, true), (&agy, true)] {
        assert_eq!(run_check_update(p, hook, t0), 0);
    }
    // unparsable local version
    plugin_with_version(&td, "x.y");
    for (p, hook) in [(&Value::Null, false), (&claude, true), (&agy, true)] {
        assert_eq!(run_check_update(p, hook, t0), 0);
    }
    // remote unavailable
    g.set("EK_CONFIG_GLOBAL", "/nonexistent/x.json");
    for (p, hook) in [(&Value::Null, false), (&claude, true), (&agy, true)] {
        assert_eq!(run_check_update(p, hook, t0), 0);
    }
    let rows: Vec<Value> = hook_events(&td.join("metrics")).into_iter().filter(|r| r["session_id"] == sid).collect();
    assert_eq!(rows.len(), 1, "only the antigravity update notice is injected");
    assert_eq!(rows[0]["hook"], "check-update.py");
    assert_eq!(rows[0]["decision"], "inject");
}
