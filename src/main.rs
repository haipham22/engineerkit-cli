mod adapter;
mod audit;
mod cli_delete;
mod cli_diff;
mod cli_edit_write;
mod cli_grep;
mod cli_ls;
mod cli_output;
mod cli_patch;
mod cli_read_ls;
mod cli_sort;
mod cli_style;
mod cli_syntax;
mod dev_rules;
mod dev_rules_env;
mod fs_bypass;
mod fs_paths;
mod fs_router;
mod lifecycle;
mod metrics_tap;
mod notice_flush;
mod post_and_session;
mod privacy;
mod prototype_guard;
mod scout_block;
mod scout_match;
mod sentry;
mod shell_parse;
mod shell_read;
#[allow(dead_code)] // spike: wired into grep/read once the 5-target build is proven
mod symbol_scope;
mod user_diff;
mod write_guards;
mod write_helpers;

/// Serializes unit tests that mutate process env vars (env is process-global).
#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

use serde_json::Value;
use std::env;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{self, Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

const VERSION: &str = match option_env!("EK_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};
static LAST_PANIC: Mutex<Option<(String, String, u32)>> = Mutex::new(None);

fn read_stdin_json() -> (String, Value) {
    let mut raw = String::new();
    let _ = io::stdin().read_to_string(&mut raw);
    let trimmed = raw.trim();
    if trimmed.is_empty() { return (raw, Value::Null); }
    (raw.clone(), serde_json::from_str(trimmed).unwrap_or(Value::Null))
}

fn delegate_python_hook(hook_name: &str, extra_args: &[String], raw_stdin: &str) -> i32 {
    let stem = hook_name.trim_end_matches(".py").replace('-', "_");
    let kebab = hook_name.trim_end_matches(".py").replace('_', "-");
    let roots = [
        env::var("CLAUDE_PLUGIN_ROOT").ok(),
        env::var("PLUGIN_ROOT").ok(),
        env::current_dir().ok().map(|p| p.to_string_lossy().into_owned()),
    ];
    let mut script: Option<PathBuf> = None;
    for root in roots.into_iter().flatten() {
        for cand in [format!("{stem}.py"), format!("{kebab}.py"), hook_name.to_string()] {
            let p = PathBuf::from(&root).join("hooks").join(cand);
            if p.is_file() { script = Some(p); break; }
        }
        if script.is_some() { break; }
    }
    let Some(script_path) = script else { return 0 };
    let Ok(mut child) = Command::new("python3").arg(&script_path).args(extra_args).stdin(Stdio::piped()).spawn() else { return 0 };
    if let Some(mut sin) = child.stdin.take() { let _ = sin.write_all(raw_stdin.as_bytes()); }
    child.wait().ok().and_then(|s| s.code()).unwrap_or(0)
}

fn print_hooks_list() -> i32 {
    println!("Unified lifecycle entrypoints (1 spawn per event):");
    println!("  ek hooks session-start    check-update + file CLI routing cheatsheet");
    println!("  ek hooks pre-invocation   dev-rules-reminder + notice-flush (Antigravity)");
    println!("  ek hooks user-prompt      dev-rules-reminder (Claude Code)");
    println!("  ek hooks pre-tool         metrics-tap + scout/privacy + write-guards + fs-router + factory");
    println!("  ek hooks post-tool        metrics-tap --post + post-edit-simplify-reminder (+ Claude user-diff)");
    println!("  ek hooks post-invocation  flush user-only markdown diffs (Antigravity)");
    println!("File CLI commands (default — zero MCP daemon):");
    println!("  ek ls | ek grep | ek read | ek sort | ek patch | ek patch-json | ek replace | ek edit | ek write | ek rm");
    0
}

fn run_doctor() -> i32 {
    println!("ek {VERSION} (rust-native, cli-default)");
    println!("metrics_dir: {}", audit::metrics_dir().display());
    if sentry::is_opted_out() { println!("sentry: disabled (opted out)"); }
    else if let Some((_, env_name, rel)) = sentry::resolve_config(VERSION) { println!("sentry: enabled (release={rel}, env={env_name})"); }
    else { println!("sentry: disabled (default off; set SENTRY_DSN to enable)"); }
    print_hooks_list()
}

fn run() -> i32 {
    let t0 = Instant::now();
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let mut idx = 0usize;
    while idx < raw_args.len() && cli_style::consume_display_flag(&raw_args[idx]) {
        idx += 1;
    }
    let args = &raw_args[idx..];
    match args.first().map(String::as_str) {
        None | Some("--help" | "-h" | "help") => { println!("Usage: ek [--color|--no-color] [--diff|--no-diff] <ls|grep|read|sort|patch|patch-json|replace|edit|write|rm | hooks <event> | check-update | doctor | --version>"); 0 }
        Some("--version" | "-V" | "version") => { println!("ek {VERSION}"); 0 }
        Some("doctor") => run_doctor(),
        Some("ls") => cli_ls::run_cli_ls(&args[1..]),
        Some("grep") => cli_grep::run_cli_grep(&args[1..]),
        Some("read") => cli_read_ls::run_cli_read(&args[1..]),
        Some("sort") => cli_sort::run_cli_sort(&args[1..]),
        Some("patch") => cli_patch::run_cli_patch(&args[1..]),
        Some("patch-json" | "patch_json") => cli_patch::run_cli_patch_json(&args[1..]),
        Some("replace") => cli_edit_write::run_cli_replace(&args[1..]),
        Some("edit") => cli_edit_write::run_cli_edit(&args[1..]),
        Some("write") => cli_edit_write::run_cli_write(&args[1..]),
        Some("rm" | "delete" | "remove") => cli_delete::run_cli_rm(&args[1..]),
        Some("check-update") => {
            let hook = args[1..].iter().any(|a| a == "--hook");
            let (_, payload) = if hook { read_stdin_json() } else { (String::new(), Value::Null) };
            post_and_session::run_check_update(&payload, hook, t0)
        }
        Some("hooks" | "hook") => {
            let Some(name) = args.get(1).map(String::as_str) else { return print_hooks_list() };
            if matches!(name, "list" | "--list" | "-l" | "--help" | "-h") { return print_hooks_list(); }
            let rest = &args[2..];
            if rest.iter().any(|a| a == "--__selftest-panic") {
                panic!("simulated hook crash for sentry selftest");
            }
            let post = rest.iter().any(|a| a == "--post") || name == "metrics-tap-post";
            let sess_start = rest.iter().any(|a| a == "--session-start");
            let (raw, payload) = read_stdin_json();
            match name {
                "session-start" => lifecycle::run_session_start(&payload, t0),
                "pre-invocation" | "user-prompt" => lifecycle::run_user_prompt(&payload, t0),
                "pre-tool" => lifecycle::run_pre_tool(&payload, t0),
                "post-tool" => lifecycle::run_post_tool(&payload, t0),
                "post-invocation" => lifecycle::run_post_invocation(&payload, t0),
                "mcp-privacy-guard" | "mcp_file_privacy_guard" | "mcp_file_privacy_guard.py" => privacy::run_mcp_privacy_guard(&payload, t0),
                "privacy-block" | "privacy_block" | "privacy_block.py" => privacy::run_privacy_block(&payload, t0),
                "scout-block" | "scout_block" | "scout_block.py" => scout_block::run_scout_block(&payload, t0),
                "pre-guard" => scout_block::run_pre_guard(&payload, t0),
                "mcp-fs-router" | "ek-mcp-fs-router" | "ek-mcp-fs-router.py" => fs_router::run_fs_router(&payload, sess_start, false, t0),
                "pre-pilot" => fs_router::run_fs_router(&payload, sess_start, true, t0),
                "metrics-tap" | "metrics-tap-post" | "ek-file-metrics-tap" | "ek-file-metrics-tap.py" => metrics_tap::run_metrics_tap(&payload, post, t0),
                "pre-mcp" => metrics_tap::run_combined_pre_mcp(&payload, t0),
                "notice-flush" | "ek_notice_flush" | "ek_notice_flush.py" => notice_flush::run_notice_flush(&payload, t0),
                "descriptive-name" | "descriptive_name" | "descriptive_name.py" => write_helpers::run_descriptive_name(&payload, t0),
                "prototype-guard" | "ek-prototype-guard" | "ek_prototype_guard" | "ek_prototype_guard.py" => prototype_guard::run_prototype_guard(&payload, t0),
                "demo-leak-guard" | "ek-demo-leak-guard" | "ek_demo_leak_guard.py" => write_guards::run_demo_leak_guard(&payload, t0),
                "write-integrity-guard" | "ek-write-integrity-guard" | "ek_write_integrity_guard.py" => write_guards::run_write_integrity_guard(&payload, t0),
                "pre-write" => write_guards::run_pre_write(&payload, t0),
                "post-edit-simplify-reminder" | "post_edit_simplify_reminder" | "post_edit_simplify_reminder.py" => post_and_session::run_post_edit_reminder(&payload, t0),
                "factory-router" | "ek-factory-router" | "ek_factory_router" | "ek_factory_router.py" => post_and_session::run_factory_router(&payload, t0),
                "dev-rules-reminder" | "dev_rules_reminder" | "dev_rules_reminder.py" => dev_rules::run_dev_rules_reminder(&payload, t0),
                "check-update" | "check-update.py" => post_and_session::run_check_update(&payload, true, t0),
                other => delegate_python_hook(other, rest, &raw),
            }
        }
        _ => 0,
    }
}

fn handle_panic_fail_open() -> i32 {
    let args: Vec<String> = env::args().skip(1).collect();
    let sub = args.first().map(String::as_str).unwrap_or("cli");
    let hook_name = args.get(1).map(String::as_str).unwrap_or("");
    let is_hook = matches!(sub, "hooks" | "hook");
    let comp = if is_hook { format!("hook:{hook_name}") } else { format!("cli:{sub}") };
    let info = LAST_PANIC.lock().ok().and_then(|mut g| g.take());
    let (msg, file, line) = info.unwrap_or_else(|| ("unhandled panic".into(), "main.rs".into(), 0));
    let _ = sentry::report_error(VERSION, "RustPanic", &msg, Some((&file, line)), &comp, &[("subcommand", sub)]);
    if is_hook && env::var_os("PLUGIN_ROOT").is_some() && env::var_os("CLAUDE_PLUGIN_ROOT").is_none() {
        let is_pre_tool = matches!(hook_name, "pre-tool" | "pre-guard" | "pre-write" | "pre-pilot" | "pre-mcp" | "privacy-block" | "scout-block" | "mcp-privacy-guard");
        println!("{}", if is_pre_tool { r#"{"decision": "allow"}"# } else { "{}" });
    }
    0
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let msg = info.payload().downcast_ref::<&str>().map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        let (file, line) = info.location().map(|l| (l.file().to_string(), l.line())).unwrap_or_else(|| ("unknown".into(), 0));
        if let Ok(mut g) = LAST_PANIC.lock() { *g = Some((msg, file, line)); }
    }));
    let code = std::panic::catch_unwind(run).unwrap_or_else(|_| handle_panic_fail_open());
    process::exit(code);
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_dispatch;
