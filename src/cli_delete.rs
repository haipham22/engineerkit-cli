use crate::cli_diff::{claude_header, render_all_lines, DOT_RED, MINUS_FG};
use crate::cli_output::{check_cli_privacy, record_cli_metric};
use crate::cli_patch::fail;
use crate::cli_style::{consume_display_flag, fmt_bytes, paint, sep_dot, BOLD, DIM, YELLOW};
use crate::user_diff;
use std::env;
use std::fs;
use std::path::Path;
use std::time::Instant;

fn count_dir_files(dir: &Path) -> (usize, usize) {
    let Ok(rd) = fs::read_dir(dir) else { return (0, 0) };
    let (mut files, mut bytes) = (0usize, 0usize);
    for e in rd.flatten() {
        let p = e.path();
        if let Ok(ft) = e.file_type() {
            if ft.is_dir() && !ft.is_symlink() {
                let (f, b) = count_dir_files(&p);
                files += f;
                bytes += b;
            } else {
                files += 1;
                bytes += e.metadata().map(|m| m.len() as usize).unwrap_or(0);
            }
        }
    }
    (files, bytes)
}

fn is_unsafe_target(raw: &str, p: &Path) -> bool {
    let trimmed = raw.trim().trim_end_matches('/');
    if matches!(trimmed, "" | "." | ".." | "/" | "~") || p.file_name().and_then(|n| n.to_str()) == Some(".git") {
        return true;
    }
    let Ok(canon) = fs::canonicalize(p) else { return false };
    if canon == Path::new("/") { return true; }
    if let Ok(cwd) = env::current_dir().and_then(fs::canonicalize) {
        if canon == cwd { return true; }
    }
    if let Ok(home) = env::var("HOME").and_then(|h| fs::canonicalize(Path::new(&h)).map_err(|_| env::VarError::NotPresent)) {
        if canon == home { return true; }
    }
    false
}

#[derive(Default)]
struct RmOpts { force: bool, recursive: bool }

/// "-f", "-r", "-rf", "-Rf", ... (dash followed only by f/r/R).
fn is_short_combo(a: &str) -> bool {
    a.starts_with('-') && a.len() > 1 && a[1..].chars().all(|c| matches!(c, 'f' | 'r' | 'R'))
}

fn apply_short_combo(o: &mut RmOpts, flags: &str) {
    o.force |= flags.contains('f');
    o.recursive |= flags.contains(['r', 'R']);
}

/// Ok(true): consumed as a flag; Ok(false): a target; Err(code): exit now (0 after --help).
fn take_rm_flag(a: &str, o: &mut RmOpts, end_flags: &mut bool) -> Result<bool, i32> {
    match a {
        "-h" | "--help" => {
            println!("Usage: ek rm [-f|--force] [-r|--recursive] [--diff|--no-diff] <file_or_dir...>");
            return Err(0);
        }
        "--" => *end_flags = true,
        _ if consume_display_flag(a) => {}
        "--force" => o.force = true,
        "--recursive" => o.recursive = true,
        _ if is_short_combo(a) => apply_short_combo(o, &a[1..]),
        _ if a.starts_with('-') => {
            eprintln!("error: unknown option '{a}' (supported: -f, -r, -rf)");
            return Err(2);
        }
        _ => return Ok(false),
    }
    Ok(true)
}

fn parse_rm_args(args: &[String]) -> Result<(RmOpts, Vec<&String>), i32> {
    let (mut o, mut end_flags, mut targets) = (RmOpts::default(), false, Vec::new());
    for a in args {
        if end_flags || !take_rm_flag(a, &mut o, &mut end_flags)? { targets.push(a); }
    }
    if targets.is_empty() {
        eprintln!("Usage: ek rm [-f] [-r] <file_or_dir...>");
        return Err(2);
    }
    Ok((o, targets))
}

fn rm_dir(fpath: &str, p: &Path, recursive: bool, t0: Instant) -> Result<(), i32> {
    if !recursive { return fail(1, format!("ek rm: '{fpath}' is a directory (pass -r to delete recursively)")); }
    let (fcount, bytes) = count_dir_files(p);
    fs::remove_dir_all(p).or_else(|e| fail(1, format!("rm -r {fpath}: {e}")))?;
    let sep = sep_dot();
    let dpath = format!("{}/", fpath.trim_end_matches('/'));
    user_diff::record_delete_diff(&dpath, &format!("Removed directory ({fcount} files, {})", fmt_bytes(bytes)), None);
    let sum = format!("Removed directory ({}{sep}{})", paint(YELLOW, &format!("dir{sep}{fcount} files")), fmt_bytes(bytes));
    let msg = claude_header(DOT_RED, "Delete", &dpath, &sum);
    record_cli_metric("delete_file", bytes, msg.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{msg}");
    Ok(())
}

fn rm_file(fpath: &str, p: &Path, raw_len: u64, t0: Instant) -> Result<(), i32> {
    let orig_txt = fs::read_to_string(p).ok();
    let (n_lines, n_bytes) = orig_txt.as_ref().map(|s| (s.lines().count(), s.len())).unwrap_or((0, raw_len as usize));
    fs::remove_file(p).or_else(|e| fail(1, format!("rm {fpath}: {e}")))?;
    let plural = if n_lines == 1 { "" } else { "s" };
    user_diff::record_delete_diff(fpath, &format!("Removed {n_lines} line{plural} (-{n_lines}, {})", fmt_bytes(n_bytes)), orig_txt.as_deref());
    let sum = format!("Removed {} line{plural} ({}{}{})", paint(BOLD, &n_lines.to_string()), paint(MINUS_FG, &format!("-{n_lines}")), sep_dot(), fmt_bytes(n_bytes));
    let mut msg = claude_header(DOT_RED, "Delete", fpath, &sum);
    let prev = orig_txt.as_deref().map(|txt| render_all_lines(txt, '-', 8)).unwrap_or_default();
    if !prev.is_empty() { msg.push('\n'); msg.push_str(&prev); }
    record_cli_metric("delete_file", n_bytes, msg.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{msg}");
    Ok(())
}

fn rm_target(raw: &str, o: &RmOpts, t0: Instant) -> Result<(), i32> {
    let fpath = check_cli_privacy(raw).or_else(|m| fail(2, m))?;
    let p = Path::new(fpath);
    if is_unsafe_target(fpath, p) { return fail(1, format!("ek rm refuses protected path '{fpath}'")); }
    let Ok(st) = fs::symlink_metadata(p) else {
        if !o.force { return fail(1, format!("rm {fpath}: No such file or directory")); }
        println!("{}", claude_header(DOT_RED, "Delete", fpath, &paint(DIM, "(already absent)")));
        return Ok(());
    };
    if st.is_dir() && !st.file_type().is_symlink() { rm_dir(fpath, p, o.recursive, t0) } else { rm_file(fpath, p, st.len(), t0) }
}

pub fn run_cli_rm(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let run = || -> Result<(), i32> {
        let (o, targets) = parse_rm_args(args)?;
        targets.into_iter().try_for_each(|raw| rm_target(raw, &o, t0))
    };
    run().map_or_else(|code| code, |()| 0)
}

/// Ok(true): consumed as a flag; Ok(false): a path; Err(()): unsupported flag.
fn take_shell_rm_flag(t: &str, o: &mut RmOpts, end_flags: &mut bool) -> Result<bool, ()> {
    match t {
        "--" => *end_flags = true,
        "--force" => o.force = true,
        _ if is_short_combo(t) => apply_short_combo(o, &t[1..]),
        "--recursive" => o.recursive = true,
        _ if t.starts_with('-') => return Err(()),
        _ => return Ok(false),
    }
    Ok(true)
}

pub fn parse_shell_rm_redirect(toks: &[String], cwd: &Path, roots: &[std::path::PathBuf]) -> Option<(String, Vec<String>)> {
    if toks.len() < 2 { return None; }
    let (mut o, mut end_f, mut rpaths) = (RmOpts::default(), false, Vec::new());
    for t in &toks[1..] {
        if end_f || !take_shell_rm_flag(t, &mut o, &mut end_f).ok()? {
            rpaths.push(crate::fs_paths::resolve_in_roots(t, cwd, roots)?);
        }
    }
    if rpaths.is_empty() { return None; }
    let flags = match (o.force, o.recursive) { (true, true) => " -rf", (true, false) => " -f", (false, true) => " -r", (false, false) => "" };
    let mut ek_cmd = format!("ek rm{flags}");
    for p in &rpaths { ek_cmd.push_str(&format!(" {}", crate::fs_paths::cli_display_path(p, cwd))); }
    Some((format!("File CLI Routing: avoid raw shell rm on workspace files — run `{ek_cmd}`."), rpaths))
}

#[cfg(test)]
mod tests;
