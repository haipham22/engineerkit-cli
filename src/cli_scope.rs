use crate::cli_grep::render_scopes;
use crate::privacy::sensitive_target;
use std::fs;
use std::path::Path;

const MAX_FILES: usize = 50;
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;
const USAGE: &str = "Usage: ek scope <file>:<line>[,<line>...] ...   (the definition enclosing each line: py, js, ts, tsx, go, rs, java)";

/// `path:3,17` -> path and 0-based rows; the last colon splits, so `C:\a.rs:3` works.
fn parse_target(arg: &str) -> Option<(&str, Vec<usize>)> {
    let (path, lines) = arg.rsplit_once(':')?;
    let rows: Option<Vec<usize>> = lines.split(',').map(|l| l.parse::<usize>().ok()?.checked_sub(1)).collect();
    rows.filter(|_| !path.is_empty()).map(|r| (path, r))
}

/// Unreadable, oversized and sensitive files are skipped: callers pass whole search results.
fn scopes_of(path: &str, rows: &[usize], out: &mut Vec<String>) {
    let p = Path::new(path);
    if sensitive_target(path).is_some() || p.metadata().map_or(true, |m| m.len() > MAX_FILE_BYTES) { return; }
    let Ok(text) = fs::read_to_string(p) else { return };
    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
    render_scopes(name, &text, path, rows, out);
}

pub fn run_cli_scope(args: &[String]) -> i32 {
    let args = if args.first().is_some_and(|a| a == "--") { &args[1..] } else { args };
    if args.first().is_some_and(|a| a == "-h" || a == "--help") { println!("{USAGE}"); return 0; }
    if args.is_empty() { eprintln!("{USAGE}"); return 2; }
    let mut out = Vec::new();
    for arg in args.iter().take(MAX_FILES) {
        let Some((path, rows)) = parse_target(arg) else { eprintln!("error: '{arg}' is not <file>:<line>[,<line>...]"); return 2 };
        scopes_of(path, &rows, &mut out);
    }
    if !out.is_empty() { println!("{}", out.join("\n")); }
    0
}

#[cfg(test)]
mod tests;
