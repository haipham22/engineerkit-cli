use crate::cli_output::{check_cli_privacy, record_cli_metric};
use crate::cli_style::{badge, consume_display_flag, fmt_path, paint, use_color, B_CYAN, CYAN, DIM, GREEN, RED};
use crate::fs_paths::{glob_regex, has_binary_ext, HEAVY_DIRS};
use crate::privacy;
use crate::user_diff;
use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

const USAGE: &str = "Usage: ek replace <pattern> <replacement> [dir_or_files...] [-g <glob>] [-E] [--dry-run]";

#[derive(Default)]
struct ReplaceArgs { pat: Option<String>, rep: Option<String>, paths: Vec<String>, glob: Option<String>, use_rx: bool, dry_run: bool }

impl ReplaceArgs {
    fn push_positional(&mut self, tok: &str) {
        if self.pat.is_none() { self.pat = Some(tok.to_string()); } else if self.rep.is_none() { self.rep = Some(tok.to_string()); } else { self.paths.push(tok.to_string()); }
    }
}

/// Err(code) means exit immediately with that code (0 after --help).
fn parse_args(args: &[String]) -> Result<ReplaceArgs, i32> {
    let mut a = ReplaceArgs::default();
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-g" | "--glob" if i + 1 < args.len() => { a.glob = Some(args[i + 1].clone()); i += 2; }
            "-E" | "--regex" => { a.use_rx = true; i += 1; }
            "--dry-run" => { a.dry_run = true; i += 1; }
            tok if consume_display_flag(tok) => i += 1,
            "-h" | "--help" => { println!("{USAGE}"); return Err(0); }
            tok if !tok.starts_with('-') => { a.push_positional(tok); i += 1; }
            _ => i += 1,
        }
    }
    Ok(a)
}

fn is_candidate_file(p: &Path, name: &str, base: &Path, glob_rx: Option<&Regex>) -> bool {
    if !p.is_file() || has_binary_ext(name) { return false; }
    let Some(grx) = glob_rx else { return true };
    let rel = p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/");
    grx.is_match(name) || grx.is_match(&rel)
}

fn collect_targets(cur: &Path, base: &Path, glob_rx: Option<&Regex>, out: &mut Vec<PathBuf>, left_out: &mut Vec<String>) {
    if cur.is_file() { out.push(cur.to_path_buf()); return; }
    let Ok(rd) = fs::read_dir(cur) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
        if p.is_symlink() { continue; } // it may lead out of the folder
        if p.is_dir() {
            if !HEAVY_DIRS.contains(&name) { collect_targets(&p, base, glob_rx, out, left_out); }
        } else if is_candidate_file(&p, name, base, glob_rx) {
            if privacy::is_left_out_of_walks(name) { left_out.push(crate::cli_grep::display_rel(&p, base)); } else { out.push(p); }
        }
    }
}

/// Without -E the replacement is literal too: escape `$` so `$1`/`$name` are not expanded.
fn replacement_for(rep: &str, use_rx: bool) -> String {
    if use_rx { rep.to_string() } else { rep.replace('$', "$$") }
}

fn build_regex(pat: &str, use_rx: bool) -> Result<Regex, i32> {
    if !use_rx { return Ok(Regex::new(&regex::escape(pat)).unwrap()); }
    Regex::new(pat).map_err(|e| { eprintln!("error: invalid regex: {e}"); 1 })
}

/// Returns (path, hit count) when the file matched and (unless dry-run) was rewritten.
fn replace_in_file(fp: &Path, rx: &Regex, rep: &str, dry_run: bool) -> Option<(String, usize)> {
    let orig = fs::read_to_string(fp).ok()?;
    let hits = rx.find_iter(&orig).count();
    if hits == 0 { return None; }
    let fp_s = fp.to_string_lossy().into_owned();
    if !dry_run {
        let replaced = rx.replace_all(&orig, rep).into_owned();
        fs::write(fp, replaced.as_bytes()).ok()?;
        user_diff::record_edit_diff("Replace", &fp_s, &format!("{hits} replacement(s)"), &orig, &replaced);
    }
    Some((fp_s, hits))
}

fn render_receipt(p_str: &str, r_str: &str, dry_run: bool, per_file: &[(String, usize)]) -> String {
    let total_hits: usize = per_file.iter().map(|(_, h)| h).sum();
    let lbl = if dry_run { "DRY-RUN" } else { "REPLACE" };
    let mut receipt = format!("{} {} replacement(s) across {} file(s)  ({} -> {})", badge(B_CYAN, "⇄", lbl), paint(GREEN, &total_hits.to_string()), per_file.len(), paint(RED, &format!("{p_str:?}")), paint(GREEN, &format!("{r_str:?}")));
    let bullet = if use_color() { paint(CYAN, "•") } else { "-".to_string() };
    for (f, h) in per_file.iter().take(5) { receipt.push_str(&format!("\n  {bullet} {} {}", fmt_path(f), paint(DIM, &format!("({h})")))); }
    if per_file.len() > 5 { receipt.push_str(&format!("\n  {}", paint(DIM, &format!("... (+{} more files)", per_file.len() - 5)))); }
    receipt
}

fn replace_all_files(mut a: ReplaceArgs, t0: Instant) -> Result<(), i32> {
    let (Some(p_str), Some(r_str)) = (a.pat.take(), a.rep.take()) else { eprintln!("error: ek replace requires <pattern> <replacement>"); return Err(2) };
    if a.paths.is_empty() { a.paths.push(".".to_string()); }
    let rx = build_regex(&p_str, a.use_rx)?;
    let rep = replacement_for(&r_str, a.use_rx);
    let glob_rx = a.glob.as_deref().and_then(glob_regex);
    let (mut files, mut left_out) = (Vec::new(), Vec::new());
    for raw_p in &a.paths {
        let bp = Path::new(check_cli_privacy(raw_p).map_err(|m| { eprintln!("error: {m}"); 2 })?);
        collect_targets(bp, bp, glob_rx.as_ref(), &mut files, &mut left_out);
    }
    let per_file: Vec<(String, usize)> = files.iter().filter_map(|fp| replace_in_file(fp, &rx, &rep, a.dry_run)).collect();
    let receipt = render_receipt(&p_str, &r_str, a.dry_run, &per_file) + &privacy::left_out_note(&left_out);
    record_cli_metric("replace_in_files", 0, receipt.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{receipt}");
    Ok(())
}

pub fn run_cli_replace(args: &[String]) -> i32 {
    let t0 = Instant::now();
    parse_args(args).and_then(|a| replace_all_files(a, t0)).map_or_else(|code| code, |()| 0)
}

#[cfg(test)]
mod tests;
