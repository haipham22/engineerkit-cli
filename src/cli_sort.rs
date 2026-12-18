use crate::cli_diff::{claude_header, DOT_GREEN};
use crate::cli_output::{check_cli_privacy, condense_output, record_cli_metric, DEFAULT_MAX_OUT, TARGETED_MAX_OUT};
use crate::cli_style::{paint, sep_dot, GREEN, RED};
use crate::user_diff;
use std::cmp::Ordering;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering as AtomOrd};
use std::time::Instant;

mod args;
use args::parse_sort_args;

static TMP_SEQ: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct SortOpts {
    unique: bool, numeric: bool, human: bool, reverse: bool, ignore_case: bool, write: bool,
    key_col: Option<usize>, sep: Option<String>, s_line: Option<usize>, e_line: Option<usize>, max_c: Option<usize>,
}

fn parse_key_col(raw: &str) -> Option<usize> {
    raw.split(',').next().unwrap_or(raw).trim().parse::<usize>().ok().filter(|&n| n >= 1)
}

fn extract_key<'a>(line: &'a str, col: Option<usize>, sep: Option<&str>) -> &'a str {
    let Some(k) = col else { return line };
    match sep.filter(|s| !s.is_empty()) {
        Some(s) => line.split(s).nth(k - 1).unwrap_or(""),
        None => line.split_whitespace().nth(k - 1).unwrap_or(""),
    }
}

fn split_num_prefix(s: &str) -> (&str, &str) {
    let t = s.trim_start();
    let bytes = t.as_bytes();
    let mut i = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let (mut has_dot, mut digits) = (false, false);
    while i < bytes.len() {
        match bytes[i] {
            b'0'..=b'9' => { digits = true; i += 1; }
            b'.' if !has_dot => { has_dot = true; i += 1; }
            _ => break,
        }
    }
    if !digits { ("", t) } else { (&t[..i], &t[i..]) }
}

fn parse_num(s: &str) -> f64 {
    let v = split_num_prefix(s).0.parse::<f64>().unwrap_or(0.0);
    if v == 0.0 { 0.0 } else { v }
}

fn parse_human(s: &str) -> f64 {
    let (num, rest) = split_num_prefix(s);
    let base = num.parse::<f64>().unwrap_or(0.0);
    if base == 0.0 { return 0.0; }
    let mult = match rest.as_bytes().first().map(u8::to_ascii_lowercase) {
        Some(b'k') => 1024.0_f64,
        Some(b'm') => 1024.0_f64.powi(2),
        Some(b'g') => 1024.0_f64.powi(3),
        Some(b't') => 1024.0_f64.powi(4),
        Some(b'p') => 1024.0_f64.powi(5),
        _ => 1.0_f64,
    };
    base * mult
}

fn cmp_key(a: &str, b: &str, opts: &SortOpts) -> Ordering {
    let (ka, kb) = (extract_key(a, opts.key_col, opts.sep.as_deref()), extract_key(b, opts.key_col, opts.sep.as_deref()));
    let ord = if opts.human { parse_human(ka).total_cmp(&parse_human(kb)) }
        else if opts.numeric { parse_num(ka).total_cmp(&parse_num(kb)) }
        else if opts.ignore_case { ka.to_lowercase().cmp(&kb.to_lowercase()) }
        else { ka.cmp(kb) };
    if opts.reverse { ord.reverse() } else { ord }
}

fn sort_lines<'a>(mut lines: Vec<&'a str>, opts: &SortOpts) -> Vec<&'a str> {
    lines.sort_by(|a, b| {
        let ord = cmp_key(a, b, opts);
        if ord != Ordering::Equal || opts.unique { ord } else if opts.reverse { b.cmp(a) } else { a.cmp(b) }
    });
    if opts.unique { lines.dedup_by(|a, b| cmp_key(a, b, opts) == Ordering::Equal); }
    lines
}

fn write_atomic(fpath: &Path, content: &str) -> io::Result<()> {
    let parent = fpath.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let tmp = parent.join(format!(".ek-sort-tmp-{}-{}", std::process::id(), TMP_SEQ.fetch_add(1, AtomOrd::Relaxed)));
    fs::write(&tmp, content)?;
    if let Err(e) = fs::rename(&tmp, fpath) { let _ = fs::remove_file(&tmp); return Err(e); }
    Ok(())
}

fn apply_flag_char(c: char, opts: &mut SortOpts) -> bool {
    match c {
        'u' => opts.unique = true,
        'n' => opts.numeric = true,
        'h' => opts.human = true,
        'r' => opts.reverse = true,
        'i' | 'f' => opts.ignore_case = true,
        'w' => opts.write = true,
        _ => return false,
    }
    true
}

fn sort_summaries(n: usize, dropped: usize) -> (String, String) {
    if dropped == 0 {
        return (format!("Sorted {n} lines"), format!("Sorted {} lines", paint(GREEN, &n.to_string())));
    }
    let plain = format!("Sorted {n} lines (removed {dropped} duplicate{})", if dropped == 1 { "" } else { "s" });
    let styled = format!("Sorted {} lines ({}{})", paint(GREEN, &n.to_string()), sep_dot(), paint(RED, &format!("-{dropped} dup")));
    (plain, styled)
}

/// Sorts one file in place; returns its receipt line, or `Err(exit_code)`.
fn sort_file_in_place(fpath: &str, opts: &SortOpts, t0: Instant) -> Result<String, i32> {
    let orig = fs::read_to_string(fpath).map_err(|e| { eprintln!("error: read {fpath}: {e}"); 1 })?;
    let orig_lines: Vec<&str> = orig.lines().collect();
    let sorted = sort_lines(orig_lines.clone(), opts);
    let mut updated = sorted.join("\n");
    if (orig.ends_with('\n') || orig.is_empty()) && !updated.is_empty() { updated.push('\n'); }
    if updated == orig { return Ok(claude_header(DOT_GREEN, "Update", fpath, "already sorted (no changes)")); }
    write_atomic(Path::new(fpath), &updated).map_err(|e| { eprintln!("error: write {fpath}: {e}"); 1 })?;
    let (plain_sum, sum) = sort_summaries(sorted.len(), orig_lines.len().saturating_sub(sorted.len()));
    user_diff::record_edit_diff("Update", fpath, &plain_sum, &orig, &updated);
    let r = claude_header(DOT_GREEN, "Update", fpath, &sum);
    record_cli_metric("sort_write", orig.len(), r.len(), t0.elapsed().as_secs_f64() * 1000.0, false, Some(orig_lines.len()));
    Ok(r)
}

fn run_sort_write(clean_files: &[String], opts: &SortOpts, t0: Instant) -> i32 {
    if clean_files.is_empty() { eprintln!("error: ek sort -w requires at least one <file>"); return 2; }
    let mut receipts = Vec::new();
    for fpath in clean_files {
        match sort_file_in_place(fpath, opts, t0) { Ok(r) => receipts.push(r), Err(code) => return code }
    }
    println!("{}", receipts.join("\n"));
    0
}

fn read_sort_input(clean_files: &[String]) -> Result<String, i32> {
    let mut raw = String::new();
    if clean_files.is_empty() {
        let _ = io::stdin().read_to_string(&mut raw);
        return Ok(raw);
    }
    for fpath in clean_files {
        let s = fs::read_to_string(fpath).map_err(|e| { eprintln!("error: read {fpath}: {e}"); 1 })?;
        if !raw.is_empty() && !raw.ends_with('\n') { raw.push('\n'); }
        raw.push_str(&s);
    }
    Ok(raw)
}

pub fn run_cli_sort(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let (opts, files) = match parse_sort_args(args) { Ok(v) => v, Err(code) => return code };
    let clean_files: Result<Vec<String>, String> = files.iter().map(|f| check_cli_privacy(f).map(str::to_string)).collect();
    let clean_files = match clean_files { Ok(v) => v, Err(m) => { eprintln!("error: {m}"); return 2; } };
    if opts.write { return run_sort_write(&clean_files, &opts, t0); }
    let raw = match read_sort_input(&clean_files) { Ok(s) => s, Err(code) => return code };
    let sorted = sort_lines(raw.lines().collect(), &opts);
    let total = sorted.len();
    let (lo, hi) = (opts.s_line.unwrap_or(1).max(1) - 1, opts.e_line.unwrap_or(total).min(total));
    let sliced = if lo < hi && lo < total { &sorted[lo..hi] } else { &[][..] };
    let body = sliced.join("\n");
    let cap = opts.max_c.unwrap_or(if opts.s_line.is_some() || opts.e_line.is_some() { TARGETED_MAX_OUT } else { DEFAULT_MAX_OUT });
    let out = condense_output(&body, cap, None);
    record_cli_metric("sort_file", raw.len(), out.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    if !out.is_empty() { println!("{out}"); }
    0
}
