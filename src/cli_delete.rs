use crate::cli_diff::{claude_header, render_all_lines, DOT_RED, MINUS_FG};
use crate::cli_output::{check_cli_privacy, record_cli_metric};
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

pub fn run_cli_rm(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let (mut force, mut recursive, mut end_flags, mut targets) = (false, false, false, Vec::new());
    for a in args {
        if !end_flags && (a == "-h" || a == "--help") {
            println!("Usage: ek rm [-f|--force] [-r|--recursive] [--diff|--no-diff] <file_or_dir...>");
            return 0;
        }
        if !end_flags && a == "--" { end_flags = true; continue; }
        if !end_flags && consume_display_flag(a) { continue; }
        if !end_flags && a == "--force" { force = true; continue; }
        if !end_flags && a == "--recursive" { recursive = true; continue; }
        if !end_flags && a.starts_with('-') && a.len() > 1 && a[1..].chars().all(|c| matches!(c, 'f' | 'r' | 'R')) {
            for c in a[1..].chars() {
                if c == 'f' { force = true; }
                if matches!(c, 'r' | 'R') { recursive = true; }
            }
            continue;
        }
        if !end_flags && a.starts_with('-') {
            eprintln!("error: unknown option '{a}' (supported: -f, -r, -rf)");
            return 2;
        }
        targets.push(a);
    }
    if targets.is_empty() {
        eprintln!("Usage: ek rm [-f] [-r] <file_or_dir...>");
        return 2;
    }
    for raw in targets {
        let fpath = match check_cli_privacy(raw) { Ok(p) => p, Err(m) => { eprintln!("error: {m}"); return 2; } };
        let p = Path::new(fpath);
        if is_unsafe_target(fpath, p) {
            eprintln!("error: ek rm refuses protected path '{fpath}'");
            return 1;
        }
        let Ok(st) = fs::symlink_metadata(p) else {
            if force {
                println!("{}", claude_header(DOT_RED, "Delete", fpath, &paint(DIM, "(already absent)")));
                continue;
            }
            eprintln!("error: rm {fpath}: No such file or directory");
            return 1;
        };
        if st.is_dir() && !st.file_type().is_symlink() {
            if !recursive {
                eprintln!("error: ek rm: '{fpath}' is a directory (pass -r to delete recursively)");
                return 1;
            }
            let (fcount, bytes) = count_dir_files(p);
            if let Err(e) = fs::remove_dir_all(p) { eprintln!("error: rm -r {fpath}: {e}"); return 1; }
            let sep = sep_dot();
            let dpath = format!("{}/", fpath.trim_end_matches('/'));
            user_diff::record_delete_diff(&dpath, &format!("Removed directory ({fcount} files, {})", fmt_bytes(bytes)), None);
            let sum = format!("Removed directory ({}{sep}{})", paint(YELLOW, &format!("dir{sep}{fcount} files")), fmt_bytes(bytes));
            let msg = claude_header(DOT_RED, "Delete", &dpath, &sum);
            record_cli_metric("delete_file", bytes, msg.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
            println!("{msg}");
        } else {
            let orig_txt = fs::read_to_string(p).ok();
            let meta = orig_txt.as_ref().map(|s| (s.lines().count(), s.len())).unwrap_or((0, st.len() as usize));
            if let Err(e) = fs::remove_file(p) { eprintln!("error: rm {fpath}: {e}"); return 1; }
            user_diff::record_delete_diff(fpath, &format!("Removed {} line{} (-{}, {})", meta.0, if meta.0 == 1 { "" } else { "s" }, meta.0, fmt_bytes(meta.1)), orig_txt.as_deref());
            let sum = format!("Removed {} line{} ({}{}{})", paint(BOLD, &meta.0.to_string()), if meta.0 == 1 { "" } else { "s" }, paint(MINUS_FG, &format!("-{}", meta.0)), sep_dot(), fmt_bytes(meta.1));
            let mut msg = claude_header(DOT_RED, "Delete", fpath, &sum);
            if let Some(ref txt) = orig_txt {
                let prev = render_all_lines(txt, '-', 8);
                if !prev.is_empty() { msg.push('\n'); msg.push_str(&prev); }
            }
            record_cli_metric("delete_file", meta.1, msg.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
            println!("{msg}");
        }
    }
    0
}

pub fn parse_shell_rm_redirect(toks: &[String], cwd: &Path, roots: &[std::path::PathBuf]) -> Option<(String, Vec<String>)> {
    if toks.len() < 2 { return None; }
    let (mut f_flg, mut r_flg, mut end_f, mut rpaths) = (false, false, false, Vec::new());
    for t in &toks[1..] {
        if !end_f && t == "--" { end_f = true; }
        else if !end_f && (t == "--force" || (t.starts_with('-') && t.len() > 1 && t[1..].chars().all(|c| matches!(c, 'f' | 'r' | 'R')))) {
            if t == "--force" || t[1..].contains('f') { f_flg = true; }
            if t != "--force" && t[1..].chars().any(|c| matches!(c, 'r' | 'R')) { r_flg = true; }
        } else if !end_f && t == "--recursive" { r_flg = true; }
        else if !end_f && t.starts_with('-') { return None; }
        else { rpaths.push(crate::fs_paths::resolve_in_roots(t, cwd, roots)?); }
    }
    if rpaths.is_empty() { return None; }
    let mut ek_cmd = String::from("ek rm");
    if f_flg && r_flg { ek_cmd.push_str(" -rf"); } else if f_flg { ek_cmd.push_str(" -f"); } else if r_flg { ek_cmd.push_str(" -r"); }
    for p in &rpaths { ek_cmd.push_str(&format!(" {}", crate::fs_paths::cli_display_path(p, cwd))); }
    Some((format!("File CLI Routing: avoid raw shell rm on workspace files — run `{ek_cmd}`."), rpaths))
}
