use crate::cli_output::{check_cli_privacy, condense_output, record_cli_metric, TARGETED_MAX_OUT};
use crate::cli_style::{badge, consume_display_flag, fmt_path, paint, use_color, B_CYAN, B_YELLOW, CYAN, DIM, GREEN, YELLOW};
use crate::fs_paths::{has_binary_ext, Glob, HEAVY_DIRS};
use crate::privacy;
use crate::symbol_scope::{scopes_for_file, Scope};
use regex::{Regex, RegexBuilder};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

const MAX_SCAN_FILE_BYTES: u64 = 2 * 1024 * 1024;

struct GrepOpts { pat: Option<String>, paths: Vec<String>, glob_pat: Option<String>, ctx: usize, files_only: bool, fixed: bool, icase: bool, scope: bool, max_c: usize, max_count: usize }

fn is_scannable_file(p: &Path, name: &str) -> bool {
    p.is_file() && !has_binary_ext(name)
        && !p.metadata().map(|m| m.len() > MAX_SCAN_FILE_BYTES).unwrap_or(true)
}

/// Like `grep -r`: a symlink is followed only when it is the path given, never inside the folder.
fn collect_search_files(base: &Path, cur: &Path, glob: Option<&Glob>, out: &mut Vec<PathBuf>, left_out: &mut Vec<String>) {
    if cur.is_file() { out.push(cur.to_path_buf()); return; }
    let Ok(rd) = fs::read_dir(cur) else { return };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|x| x.path())).collect();
    entries.sort();
    for p in entries {
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
        if p.is_symlink() { continue; }
        if p.is_dir() {
            if !HEAVY_DIRS.contains(&name) { collect_search_files(base, &p, glob, out, left_out); }
        } else if is_scannable_file(&p, name) {
            let rel = display_rel(&p, base);
            if !glob.is_none_or(|g| g.allows(&rel)) { continue; }
            if privacy::is_left_out_of_walks(&rel) { left_out.push(display_full(&p)); } else { out.push(p); }
        }
    }
}

/// Applies one argument at `args[i]`; returns how many args it consumed, or `Err(exit_code)`.
fn apply_grep_arg(args: &[String], i: usize, o: &mut GrepOpts) -> Result<usize, i32> {
    let next = args.get(i + 1);
    match (args[i].as_str(), next) {
        ("-e" | "--pattern", Some(v)) => o.pat = Some(v.clone()),
        ("-g" | "--glob", Some(v)) => o.glob_pat = Some(v.clone()),
        ("-C" | "--context", Some(v)) => o.ctx = v.parse().unwrap_or(0).min(8),
        ("-m" | "--max-count", Some(v)) => match v.parse() {
            Ok(n) if n > 0 => o.max_count = n,
            _ => { eprintln!("error: -m needs a positive number, got '{v}'"); return Err(2); }
        },
        ("--max" | "--max-chars", Some(v)) => o.max_c = v.parse().unwrap_or(TARGETED_MAX_OUT),
        ("-l" | "--files-only" | "--files-with-matches", _) => { o.files_only = true; return Ok(1); }
        ("-F" | "--fixed" | "--fixed-strings", _) => { o.fixed = true; return Ok(1); }
        ("-i" | "--ignore-case", _) => { o.icase = true; return Ok(1); }
        ("--scope", _) => { o.scope = true; return Ok(1); }
        (tok, _) if consume_display_flag(tok) => return Ok(1),
        ("-h" | "--help", _) => { println!("Usage: ek grep <pattern> [dir_or_files...] [-g <glob>] [-C <ctx>] [-m <max matches, all files>] [-l] [-F] [-i] [--scope]"); return Err(0); }
        (tok, _) if !tok.starts_with('-') => {
            if o.pat.is_none() { o.pat = Some(tok.to_string()); } else { o.paths.push(tok.to_string()); }
            return Ok(1);
        }
        _ => return Ok(1),
    }
    Ok(2)
}

fn parse_grep_args(args: &[String]) -> Result<GrepOpts, i32> {
    let mut o = GrepOpts { pat: None, paths: Vec::new(), glob_pat: None, ctx: 0, files_only: false, fixed: false, icase: false, scope: false, max_c: TARGETED_MAX_OUT, max_count: usize::MAX };
    let mut i = 0usize;
    while i < args.len() { i += apply_grep_arg(args, i, &mut o)?; }
    if o.paths.is_empty() { o.paths.push(".".to_string()); }
    Ok(o)
}

pub(crate) fn display_rel(fp: &Path, base_path: &Path) -> String {
    if base_path.is_file() {
        fp.file_name().unwrap_or(fp.as_os_str()).to_string_lossy().into_owned()
    } else {
        fp.strip_prefix(base_path).unwrap_or(fp).to_string_lossy().replace('\\', "/")
    }
}

/// A path as the user can type it again.
pub(crate) fn display_full(fp: &Path) -> String {
    let full = fp.to_string_lossy().replace('\\', "/");
    full.strip_prefix("./").map(str::to_string).unwrap_or(full)
}

/// Marks lines to keep (the first `limit` matches + context) and returns every 0-based match index; stops at the first match when `files_only`.
fn mark_matches(lines: &[&str], rx: &Regex, ctx: usize, files_only: bool, limit: usize) -> (Vec<bool>, Vec<usize>) {
    let (mut keep, mut hits) = (vec![false; lines.len()], Vec::new());
    for idx in lines.iter().enumerate().filter(|(_, l)| rx.is_match(l)).map(|(idx, _)| idx) {
        hits.push(idx);
        if files_only { break; }
        if hits.len() > limit { continue; }
        for flag in &mut keep[idx.saturating_sub(ctx)..(idx + ctx + 1).min(lines.len())] { *flag = true; }
    }
    (keep, hits)
}

/// One `rel:start-end Outer/inner ← l1,l2` line per enclosing definition, keyed by start line so overloads stay apart.
pub(crate) fn render_scopes(name: &str, text: &str, rel: &str, hits: &[usize], out_lines: &mut Vec<String>) {
    let lines: Vec<usize> = hits.iter().map(|i| i + 1).collect();
    let Some(scopes) = scopes_for_file(name, text, &lines) else { return };
    let mut by_start: BTreeMap<usize, (Scope, Vec<usize>)> = BTreeMap::new();
    for (line, sc) in lines.iter().zip(scopes) {
        let Some(sc) = sc else { continue };
        by_start.entry(sc.start).or_insert_with(|| (sc, Vec::new())).1.push(*line);
    }
    for (sc, ls) in by_start.values() {
        let ls: Vec<String> = ls.iter().map(|l| l.to_string()).collect();
        out_lines.push(paint(DIM, &format!("  ↳ {rel}:{}-{} {} ← {}", sc.start, sc.end, sc.path, ls.join(","))));
    }
}

fn render_hits(lines: &[&str], keep: &[bool], rel: &str, rx: &Regex, out_lines: &mut Vec<String>) {
    for (idx, _) in keep.iter().enumerate().filter(|(_, &k)| k) {
        let body = if use_color() { rx.replace_all(lines[idx], |caps: &regex::Captures| paint(B_YELLOW, &caps[0])).into_owned() } else { lines[idx].to_string() };
        out_lines.push(format!("{}:{}: {body}", paint(CYAN, rel), paint(YELLOW, &(idx + 1).to_string())));
    }
}

#[derive(Default)]
struct ScanTally { match_count: usize, shown: usize, file_hits: usize, raw_scanned: usize, out_lines: Vec<String> }

fn scan_file(fp: &Path, rel: &str, rx: &Regex, o: &GrepOpts, t: &mut ScanTally) {
    let Ok(bytes) = fs::read(fp) else { return };
    if bytes.iter().take(512).any(|&b| b == 0) { return; }
    let text = String::from_utf8_lossy(&bytes);
    t.raw_scanned += text.len();
    let lines: Vec<&str> = text.lines().collect();
    let room = o.max_count - t.shown;
    let (keep, hits) = mark_matches(&lines, rx, o.ctx, o.files_only, room);
    if hits.is_empty() { return; }
    t.file_hits += 1;
    t.match_count += hits.len();
    let shown = &hits[..hits.len().min(room)];
    if shown.is_empty() { return; }
    t.shown += shown.len();
    if o.files_only { t.out_lines.push(paint(CYAN, rel)); return; }
    render_hits(&lines, &keep, rel, rx, &mut t.out_lines);
    if o.scope {
        let name = fp.file_name().and_then(|n| n.to_str()).unwrap_or("");
        render_scopes(name, &text, rel, shown, &mut t.out_lines);
    }
}

pub fn run_cli_grep(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let mut o = match parse_grep_args(args) { Ok(o) => o, Err(code) => return code };
    let Some(raw_pat) = o.pat.take() else { eprintln!("error: ek grep requires <pattern>"); return 2 };
    let bases: Result<Vec<&str>, String> = o.paths.iter().map(|p| check_cli_privacy(p)).collect();
    let bases = match bases { Ok(b) => b, Err(msg) => { eprintln!("error: {msg}"); return 2; } };
    let expr = if o.fixed { regex::escape(&raw_pat) } else { raw_pat };
    let rx = match RegexBuilder::new(&expr).case_insensitive(o.icase).build() { Ok(r) => r, Err(e) => { eprintln!("error: invalid regex: {e}"); return 1; } };
    let glob = match o.glob_pat.as_deref().map(Glob::new).transpose() { Ok(g) => g, Err(e) => { eprintln!("error: {e}"); return 1; } };
    if let Some(missing) = bases.iter().find(|b| !Path::new(b).exists()) { eprintln!("error: path does not exist: {missing}"); return 1; }
    let (mut t, mut left_out) = (ScanTally::default(), Vec::new());
    for base in bases.iter().map(Path::new) {
        let mut files = Vec::new();
        collect_search_files(base, base, glob.as_ref(), &mut files, &mut left_out);
        for fp in &files {
            let rel = if bases.len() > 1 { display_full(fp) } else { display_rel(fp, base) };
            scan_file(fp, &rel, &rx, &o, &mut t);
        }
    }
    let (hdr, p_disp) = (badge(B_CYAN, "🔍", "GREP"), bases.iter().map(|b| fmt_path(b)).collect::<Vec<_>>().join(", "));
    let body = if t.match_count == 0 {
        format!("{hdr} 0 match(es) under {p_disp}\n{}", paint(DIM, "(no matches)"))
    } else {
        let cut = if t.shown < t.match_count { format!(" (showing first {}, raise -m for more)", t.shown) } else { String::new() };
        format!("{hdr} {} match(es) in {} file(s) under {p_disp}{cut}\n{}", paint(GREEN, &t.match_count.to_string()), t.file_hits, t.out_lines.join("\n"))
    };
    let out = condense_output(&body, o.max_c, None) + &privacy::left_out_note(&left_out);
    record_cli_metric("grep_files", t.raw_scanned, out.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{out}");
    0
}

#[cfg(test)]
mod tests;
