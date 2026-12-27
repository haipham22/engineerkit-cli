mod audit;
mod cli_delete;
mod cli_diff;
mod cli_edit_write;
mod cli_grep;
mod cli_ls;
mod cli_output;
mod cli_patch;
mod cli_read_ls;
mod cli_scope;
mod cli_sort;
mod cli_style;
mod cli_syntax;
mod fs_paths;
mod privacy;
mod sentry;
mod symbol_scope;
mod user_diff;

/// Serializes unit tests that mutate process env vars (env is process-global).
#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

use std::env;
use std::process;
use std::sync::Mutex;

const VERSION: &str = match option_env!("EK_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};
static LAST_PANIC: Mutex<Option<(String, String, u32)>> = Mutex::new(None);

fn print_help() -> i32 {
    println!("Usage: ek [--color|--no-color] [--diff|--no-diff] <command> [args]   (`ek <command> --help` for options)");
    println!("  ls | read | grep | scope      look at files");
    println!("  write | edit | patch | patch-json | replace | sort | rm      change files");
    println!("  doctor | --version");
    0
}

fn run_doctor() -> i32 {
    println!("ek {VERSION}");
    println!("metrics_dir: {}", audit::metrics_dir().display());
    if sentry::is_opted_out() { println!("sentry: disabled (opted out)"); }
    else if let Some((_, env_name, rel)) = sentry::resolve_config(VERSION) { println!("sentry: enabled (release={rel}, env={env_name})"); }
    else { println!("sentry: disabled (default off; set SENTRY_DSN to enable)"); }
    0
}

/// engineerkit before 2.9.15 still calls `ek hooks <event>`: never block it, but say what stopped working.
fn hooks_moved(event: &str, antigravity: bool) -> Option<String> {
    const NOTICE: &str = "This ek only works on files; its hooks moved into engineerkit. Update engineerkit to 2.9.15 or later: until then its guards and reminders are off.";
    eprintln!("{NOTICE}");
    match (antigravity, event) {
        (true, "pre-tool") => Some(r#"{"decision": "allow"}"#.into()),
        (true, _) => Some("{}".into()),
        (false, "session-start") => Some(serde_json::json!({"systemMessage": NOTICE}).to_string()),
        (false, _) => None,
    }
}

fn run() -> i32 {
    let raw_args: Vec<String> = env::args().skip(1).collect();
    let mut idx = 0usize;
    while idx < raw_args.len() && cli_style::consume_display_flag(&raw_args[idx]) {
        idx += 1;
    }
    let args = &raw_args[idx..];
    match args.first().map(String::as_str) {
        None | Some("--help" | "-h" | "help") => print_help(),
        Some("--version" | "-V" | "version") => { println!("ek {VERSION}"); 0 }
        Some("doctor") => run_doctor(),
        Some("ls") => cli_ls::run_cli_ls(&args[1..]),
        Some("grep") => cli_grep::run_cli_grep(&args[1..]),
        Some("scope") => cli_scope::run_cli_scope(&args[1..]),
        Some("read") => cli_read_ls::run_cli_read(&args[1..]),
        Some("sort") => cli_sort::run_cli_sort(&args[1..]),
        Some("patch") => cli_patch::run_cli_patch(&args[1..]),
        Some("patch-json" | "patch_json") => cli_patch::run_cli_patch_json(&args[1..]),
        Some("replace") => cli_edit_write::run_cli_replace(&args[1..]),
        Some("edit") => cli_edit_write::run_cli_edit(&args[1..]),
        Some("write") => cli_edit_write::run_cli_write(&args[1..]),
        Some("rm" | "delete" | "remove") => cli_delete::run_cli_rm(&args[1..]),
        Some("hooks" | "hook") => {
            let antigravity = env::var_os("PLUGIN_ROOT").is_some() && env::var_os("CLAUDE_PLUGIN_ROOT").is_none();
            if let Some(reply) = hooks_moved(args.get(1).map_or("", String::as_str), antigravity) { println!("{reply}"); }
            0
        }
        Some("--__selftest-panic") => panic!("simulated crash for sentry selftest"),
        _ => 0,
    }
}

fn report_panic() -> i32 {
    let sub = env::args().nth(1).unwrap_or_default();
    let (msg, file, line) = LAST_PANIC.lock().ok().and_then(|mut g| g.take()).unwrap_or_else(|| ("unhandled panic".into(), "main.rs".into(), 0));
    eprintln!("error: ek crashed: {msg} ({file}:{line})");
    let _ = sentry::report_error(VERSION, "RustPanic", &msg, Some((&file, line)), &format!("cli:{sub}"), &[("subcommand", &sub)]);
    1
}

fn main() {
    std::panic::set_hook(Box::new(|info| {
        let msg = info.payload().downcast_ref::<&str>().map(|s| (*s).to_string())
            .or_else(|| info.payload().downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "panic".into());
        let (file, line) = info.location().map(|l| (l.file().to_string(), l.line())).unwrap_or_else(|| ("unknown".into(), 0));
        if let Ok(mut g) = LAST_PANIC.lock() { *g = Some((msg, file, line)); }
    }));
    let code = std::panic::catch_unwind(run).unwrap_or_else(|_| report_panic());
    process::exit(code);
}

#[cfg(test)]
mod tests;
