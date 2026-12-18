use crate::adapter::{self, Runtime};
use crate::audit;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::thread;
use std::time::{Duration, Instant};

const EDIT_THRESHOLD: i64 = 5;
const REMINDER_COOLDOWN_MS: f64 = 10.0 * 60.0 * 1000.0;
const SESSION_TTL_MS: f64 = 2.0 * 60.0 * 60.0 * 1000.0;
const FILE_SUFFIXES: &[&str] = &[
    ".md", ".ts", ".tsx", ".js", ".jsx", ".py", ".json", ".html", ".css", ".go", ".rs", ".sql", ".sh", ".yaml", ".yml", ".toml",
];

fn fresh_simplify_session(now_ms: f64) -> Value {
    json!({"startTime": now_ms, "editCount": 0, "modifiedFiles": [], "lastReminder": 0.0, "simplifierRun": false})
}

pub fn evaluate_post_edit_reminder(ev: &adapter::NormalizedEvent, cfg: &Value) -> Option<String> {
    if !adapter::is_hook_enabled(cfg, "post-edit-simplify-reminder") || !matches!(ev.tool_name.as_str(), "Edit" | "Write" | "MultiEdit") {
        return None;
    }
    let now_ms = audit::now_sec_ms() * 1000.0;
    let track_path = env::temp_dir().join("simplify-session.json");
    let mut sess = fs::read_to_string(&track_path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .filter(|v| v.is_object() && now_ms - v.get("startTime").and_then(Value::as_f64).unwrap_or(0.0) <= SESSION_TTL_MS)
        .unwrap_or_else(|| fresh_simplify_session(now_ms));
    let edit_count = sess.get("editCount").and_then(Value::as_i64).unwrap_or(0) + 1;
    let mut files: Vec<String> = sess.get("modifiedFiles").and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
    let fp = ev.tool_input.get("file_path").or_else(|| ev.tool_input.get("path")).and_then(Value::as_str).unwrap_or("");
    if !fp.is_empty() && !files.iter().any(|f| f == fp) { files.push(fp.to_string()); }
    let simplifier_run = sess.get("simplifierRun").and_then(Value::as_bool).unwrap_or(false);
    let mut last_rem = sess.get("lastReminder").and_then(Value::as_f64).unwrap_or(0.0);
    let should_remind = edit_count >= EDIT_THRESHOLD && !simplifier_run && (now_ms - last_rem > REMINDER_COOLDOWN_MS);
    let ctx = if should_remind {
        last_rem = now_ms;
        Some(format!(
            "\n\n[Over-Engineering Review Reminder] You have modified {} files in this session. Run the `ponytail-review` skill on the recently edited files to strip unneeded complexity before proceeding to code review.",
            files.len()
        ))
    } else {
        None
    };
    if let Some(o) = sess.as_object_mut() {
        o.insert("editCount".into(), json!(edit_count));
        o.insert("modifiedFiles".into(), json!(files));
        o.insert("lastReminder".into(), json!(last_rem));
    }
    let _ = fs::write(&track_path, serde_json::to_string_pretty(&sess).unwrap_or_else(|_| sess.to_string()));
    ctx
}

pub fn run_post_edit_reminder(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    let ctx = evaluate_post_edit_reminder(&ev, &cfg);
    adapter::emit_allow_ctx(&ev, "post_edit_simplify_reminder.py", "PostToolUse", ctx.as_deref(), t0)
}

pub fn run_factory_router(payload: &Value, t0: Instant) -> i32 {
    static PATH_RE: OnceLock<Regex> = OnceLock::new();
    let ev = adapter::normalize_event(payload);
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if !adapter::is_hook_enabled(&cfg, "ek-factory-router") || ev.runtime == Runtime::Antigravity || ev.tool_name != "ExitPlanMode" {
        return adapter::emit_allow(&ev, "ek_factory_router.py", "PreToolUse", false, t0);
    }
    let plan = ev.tool_input.get("plan").and_then(Value::as_str).unwrap_or("");
    if plan.is_empty() || !ev.cwd.join("context/ROADMAP.md").is_file() {
        return adapter::emit_allow(&ev, "ek_factory_router.py", "PreToolUse", false, t0);
    }
    let min_files = cfg.get("factoryRouter").and_then(|f| f.get("minFiles")).and_then(Value::as_u64).unwrap_or(6) as usize;
    let rx = PATH_RE.get_or_init(|| Regex::new(r"[A-Za-z0-9_\-./]+\.[A-Za-z0-9]{1,5}\b").unwrap());
    let mut touches = BTreeSet::new();
    for m in rx.find_iter(plan) {
        let s = m.as_str();
        if let Some(dot) = s.rfind('.') {
            let ext = s[dot..].to_ascii_lowercase();
            if FILE_SUFFIXES.contains(&ext.as_str()) {
                touches.insert(s.trim_matches('.').to_ascii_lowercase());
            }
        }
    }
    if touches.len() < min_files {
        return adapter::emit_allow(&ev, "ek_factory_router.py", "PreToolUse", false, t0);
    }
    let listing: Vec<&str> = touches.iter().take(8).map(String::as_str).collect();
    let msg = format!(
        "factory router: blocked - plan is factory-sized\n  {} distinct files touched (threshold {min_files}): {}\n  route through the factory driver command instead: one ROADMAP item\n  per session (spec -> prototype gate -> implementer -> gates -> sync),\n  or split this plan into smaller items first.\n  override: .ek.json factoryRouter.minFiles, or disable with\n  .ek.json hooks.\"ek-factory-router\": false\n",
        touches.len(),
        listing.join(", ")
    );
    adapter::emit_block(&ev, "ek_factory_router.py", "PreToolUse", &msg, "deny", t0)
}

pub fn semver_tuple(tag: &str) -> Option<(u64, u64, u64)> {
    let clean = tag.trim().strip_prefix('v').unwrap_or_else(|| tag.trim());
    let mut parts = clean.split('.');
    let (a, b, c) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    parts.next().is_none().then_some((a, b, c))
}

fn local_version(plugin_root: &Path) -> Option<String> {
    let cands = [
        PathBuf::from("package.json"),
        plugin_root.join(".claude-plugin/plugin.json"),
        plugin_root.join(".antigravity-plugin/plugin.json"),
        plugin_root.join("plugin.json"),
    ];
    for p in cands {
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Some(v) = serde_json::from_str::<Value>(&raw).ok().and_then(|j| j.get("version").and_then(Value::as_str).map(String::from)) {
                if !v.is_empty() { return Some(v); }
            }
        }
    }
    None
}

fn latest_remote_tag() -> Option<String> {
    if env::var("EK_CONFIG_GLOBAL").ok().is_some_and(|p| p.starts_with("/nonexistent")) { return None; }
    let Ok(mut child) = Command::new("git")
        .args(["ls-remote", "--tags", "origin", "v*", "--sort=-v:refname"])
        .stdout(Stdio::piped()).stderr(Stdio::null()).spawn() else { return None };
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Ok(Some(_)) = child.try_wait() { break; }
        if Instant::now() >= deadline { let _ = child.kill(); let _ = child.wait(); return None; }
        thread::sleep(Duration::from_millis(25));
    }
    let out = child.wait_with_output().ok()?;
    if !out.status.success() { return None; }
    let text = String::from_utf8_lossy(&out.stdout);
    let (mut best, mut best_key) = (None, None);
    for line in text.lines() {
        let ref_part = line.rsplit('\t').next().unwrap_or("").trim();
        let tag = ref_part.rsplit('/').next().unwrap_or(ref_part).trim_end_matches("^{}");
        if let Some(k) = semver_tuple(tag) {
            if best_key.is_none_or(|bk| k > bk) { best_key = Some(k); best = Some(tag.to_string()); }
        }
    }
    best
}

pub fn check_update_notice(ev: &adapter::NormalizedEvent) -> Option<String> {
    let loc = local_version(&ev.plugin_root)?;
    let rem = latest_remote_tag()?;
    let (lv, rv) = (semver_tuple(&loc)?, semver_tuple(&rem)?);
    if rv <= lv { return None; }
    let cmd = if ev.runtime == Runtime::Antigravity { "/plugin" } else { "/plugin marketplace update engineerkit" };
    Some(format!("[EngineerKit] EngineerKit update available: {rem} (installed {loc}). Update with {cmd}."))
}

pub fn run_check_update(payload: &Value, hook_mode: bool, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    let is_agy = hook_mode && ev.runtime == Runtime::Antigravity;
    let local = local_version(&ev.plugin_root);
    let remote = latest_remote_tag();
    let (Some(loc), Some(rem)) = (local, remote) else {
        if is_agy { println!("{{}}"); } else if !hook_mode { println!("version metadata unreadable"); }
        return 0;
    };
    let (Some(lv), Some(rv)) = (semver_tuple(&loc), semver_tuple(&rem)) else {
        if is_agy { println!("{{}}"); } else if !hook_mode { println!("version metadata unreadable"); }
        return 0;
    };
    if rv <= lv {
        if is_agy { println!("{{}}"); } else if !hook_mode { println!("EngineerKit up to date (installed {loc}, latest {rem})."); }
        return 0;
    }
    let cmd = if is_agy { "/plugin" } else { "/plugin marketplace update engineerkit" };
    let notice = format!("EngineerKit update available: {rem} (installed {loc}). Update with {cmd}.");
    if is_agy {
        adapter::emit_inject(&ev, "check-update.py", "SessionStart", &format!("[EngineerKit] {notice}"), t0)
    } else if hook_mode {
        println!("[EngineerKit] {notice}");
        0
    } else {
        println!("{notice}");
        0
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_update;
