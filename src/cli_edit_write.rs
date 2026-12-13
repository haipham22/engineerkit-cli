use crate::cli_output::{check_cli_privacy, record_cli_metric};
use crate::cli_patch::validate_syntax;
use crate::cli_diff::{claude_header, claude_stat, render_all_lines, render_hunk, DOT_GREEN, PLUS_FG};
use crate::cli_style::{badge, consume_display_flag, fmt_bytes, fmt_path, paint, sep_dot, tip_line, use_color, use_diff, B_CYAN, BOLD, CYAN, DIM, GREEN, RED};
use crate::fs_paths::has_binary_ext;
use crate::privacy;
use crate::user_diff;
use crate::scout_match::DEFAULT_PATTERNS;
use crate::write_helpers::glob_regex;
use regex::Regex;
use serde_json::Value;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn read_stdin_raw() -> String { let mut s = String::new(); let _ = io::stdin().read_to_string(&mut s); s }

pub fn run_cli_write(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let (mut file, mut text_opt, mut i) = (None::<String>, None::<String>, 0usize);
    while i < args.len() {
        match args[i].as_str() {
            "--text" | "--content" if i + 1 < args.len() => { text_opt = Some(args[i + 1].clone()); i += 2; }
            "--stdin" | "-" => { i += 1; }
            tok if consume_display_flag(tok) => { i += 1; }
            "-h" | "--help" => { println!("Usage: ek write <file> [--text '...' | <<'EOF'] [--diff|--no-diff] [--color|--no-color]"); return 0; }
            tok if !tok.starts_with('-') && file.is_none() => { file = Some(tok.to_string()); i += 1; }
            _ => { i += 1; }
        }
    }
    let Some(raw_f) = file else { eprintln!("error: ek write requires <file>"); return 2 };
    let fpath = match check_cli_privacy(&raw_f) { Ok(p) => p, Err(m) => { eprintln!("error: {m}"); return 2; } };
    let existed = fs::read_to_string(fpath).ok();
    let existed_lines = existed.as_ref().map(|s| s.lines().count()).unwrap_or(0);
    let content = text_opt.unwrap_or_else(read_stdin_raw);
    if let Some(parent) = Path::new(fpath).parent().filter(|p| !p.as_os_str().is_empty()) {
        if let Err(e) = fs::create_dir_all(parent) { eprintln!("error: mkdir {}: {e}", parent.display()); return 1; }
    }
    if let Err(e) = fs::write(fpath, &content) { eprintln!("error: write {fpath}: {e}"); return 1; }
    let n_lines = content.lines().count();
    let sz = fmt_bytes(content.len());
    let mut receipt = if let Some(ref prev) = existed {
        let sum = format!("Overwrote {existed_lines} -> {n_lines} lines ({sz})");
        user_diff::record_edit_diff("Write", fpath, &sum, prev, &content);
        let mut r = claude_header(DOT_GREEN, "Write", fpath, &sum);
        let h = render_hunk(prev, &content, 24);
        if !h.is_empty() { r.push('\n'); r.push_str(&h); }
        r
    } else {
        user_diff::record_new_file_diff(fpath, &format!("Wrote {n_lines} line{} (+{n_lines}, {sz})", if n_lines == 1 { "" } else { "s" }), &content);
        let sum = format!("Wrote {} line{} ({}{}{sz})", paint(BOLD, &n_lines.to_string()), if n_lines == 1 { "" } else { "s" }, paint(PLUS_FG, &format!("+{n_lines}")), sep_dot());
        let mut r = claude_header(DOT_GREEN, "Write", fpath, &sum);
        let prev_blk = render_all_lines(&content, '+', 12);
        if !prev_blk.is_empty() { r.push('\n'); r.push_str(&prev_blk); }
        r
    };
    if existed_lines >= 15 {
        receipt.push_str(&format!("\n{}", tip_line(&format!("overwrote {existed_lines}L file - prefer `ek patch` for targeted edits"))));
    }
    record_cli_metric("write_file", content.len(), receipt.len(), t0.elapsed().as_secs_f64() * 1000.0, false, Some(n_lines));
    println!("{receipt}");
    0
}

pub fn run_cli_edit(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let (mut file, mut olds, mut news, mut json_stdin, mut i) = (None::<String>, Vec::new(), Vec::new(), false, 0usize);
    while i < args.len() {
        match args[i].as_str() {
            "--old" | "--old-text" if i + 1 < args.len() => { olds.push(args[i + 1].clone()); i += 2; }
            "--new" | "--new-text" if i + 1 < args.len() => { news.push(args[i + 1].clone()); i += 2; }
            "--json-stdin" | "--spec-stdin" => { json_stdin = true; i += 1; }
            tok if consume_display_flag(tok) => { i += 1; }
            "-h" | "--help" => { println!("Usage: ek edit <file> --old '<old>' --new '<new>' [--diff|--no-diff] [--color|--no-color] | --json-stdin <<'EOF'"); return 0; }
            tok if !tok.starts_with('-') && file.is_none() => { file = Some(tok.to_string()); i += 1; }
            _ => { i += 1; }
        }
    }
    let Some(raw_f) = file else { eprintln!("error: ek edit requires <file>"); return 2 };
    let fpath = match check_cli_privacy(&raw_f) { Ok(p) => p, Err(m) => { eprintln!("error: {m}"); return 2; } };
    let mut content = match fs::read_to_string(fpath) { Ok(s) => s, Err(e) => { eprintln!("error: {fpath}: {e}"); return 1; } };
    let orig_len = content.len();
    let edits: Vec<(String, String)> = if json_stdin {
        let Ok(v) = serde_json::from_str::<Value>(&read_stdin_raw()) else { eprintln!("error: invalid JSON on stdin"); return 2 };
        if let Some(arr) = v.get("edits").and_then(Value::as_array) {
            arr.iter().filter_map(|e| Some((
                e.get("old_text").or_else(|| e.get("oldText"))?.as_str()?.to_string(),
                e.get("new_text").or_else(|| e.get("newText"))?.as_str()?.to_string(),
            ))).collect()
        } else {
            let Some(o) = v.get("old_text").or_else(|| v.get("oldText")).and_then(Value::as_str) else { eprintln!("error: missing old_text"); return 2 };
            vec![(o.to_string(), v.get("new_text").or_else(|| v.get("newText")).and_then(Value::as_str).unwrap_or("").to_string())]
        }
    } else {
        if olds.is_empty() || olds.len() != news.len() {
            eprintln!("error: ek edit requires matching --old and --new pairs (got {} --old, {} --new)", olds.len(), news.len());
            return 2;
        }
        olds.into_iter().zip(news).collect()
    };
    let orig_content = if use_diff() || user_diff::is_queue_active() { Some(content.clone()) } else { None };
    let (mut added, mut removed, mut max_old_l) = (0usize, 0usize, 0usize);
    for (o, n) in &edits {
        if !content.contains(o.as_str()) { eprintln!("error: old_text not found in {fpath}"); return 1; }
        let ol = o.lines().count().max(1);
        max_old_l = max_old_l.max(ol);
        removed += ol;
        added += n.lines().count();
        content = content.replacen(o.as_str(), n.as_str(), 1);
    }
    if let Err(e) = validate_syntax(fpath, &content) { eprintln!("error: {e}"); return 1; }
    if let Err(e) = fs::write(fpath, &content) { eprintln!("error: write {fpath}: {e}"); return 1; }
    let mut receipt = claude_header(DOT_GREEN, "Update", fpath, &claude_stat(added, removed));
    if let Some(ref before) = orig_content {
        user_diff::record_edit_diff("Update", fpath, &user_diff::plain_stat(added, removed), before, &content);
        let hunk = render_hunk(before, &content, 24);
        if !hunk.is_empty() { receipt.push('\n'); receipt.push_str(&hunk); }
    }
    if fpath.to_lowercase().ends_with(".json") {
        receipt.push_str(&format!("\n{}", tip_line("prefer `ek patch-json <file> --set k=v` for JSON edits")));
    } else if max_old_l >= 8 {
        receipt.push_str(&format!("\n{}", tip_line(&format!("old_text was {max_old_l}L - prefer `ek patch` for >=8L blocks"))));
    }
    record_cli_metric("edit_file", orig_len, receipt.len(), t0.elapsed().as_secs_f64() * 1000.0, false, Some(max_old_l));
    println!("{receipt}");
    0
}

fn collect_targets(cur: &Path, base: &Path, glob_rx: Option<&Regex>, out: &mut Vec<PathBuf>) {
    if cur.is_file() { out.push(cur.to_path_buf()); return; }
    let Ok(rd) = fs::read_dir(cur) else { return };
    for e in rd.flatten() {
        let p = e.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
        if p.is_dir() {
            if !DEFAULT_PATTERNS.contains(&name) { collect_targets(&p, base, glob_rx, out); }
        } else if p.is_file() && !has_binary_ext(name) && !privacy::is_privacy_sensitive(name) {
            if let Some(grx) = glob_rx {
                let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                if !grx.is_match(name) && !grx.is_match(&rel) { continue; }
            }
            out.push(p);
        }
    }
}

pub fn run_cli_replace(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let (mut pat, mut rep, mut paths, mut glob_pat, mut use_rx, mut dry_run, mut i) = (None::<String>, None::<String>, Vec::new(), None::<String>, false, false, 0usize);
    while i < args.len() {
        match args[i].as_str() {
            "-g" | "--glob" if i + 1 < args.len() => { glob_pat = Some(args[i + 1].clone()); i += 2; }
            "-E" | "--regex" => { use_rx = true; i += 1; }
            "--dry-run" => { dry_run = true; i += 1; }
            tok if consume_display_flag(tok) => { i += 1; }
            "-h" | "--help" => { println!("Usage: ek replace <pattern> <replacement> [dir_or_files...] [-g <glob>] [-E] [--dry-run]"); return 0; }
            tok if !tok.starts_with('-') => {
                if pat.is_none() { pat = Some(tok.to_string()); } else if rep.is_none() { rep = Some(tok.to_string()); } else { paths.push(tok.to_string()); }
                i += 1;
            }
            _ => { i += 1; }
        }
    }
    let (Some(p_str), Some(r_str)) = (pat, rep) else { eprintln!("error: ek replace requires <pattern> <replacement>"); return 2 };
    if paths.is_empty() { paths.push(".".to_string()); }
    let rx = if use_rx { match Regex::new(&p_str) { Ok(r) => r, Err(e) => { eprintln!("error: invalid regex: {e}"); return 1; } } } else { Regex::new(&regex::escape(&p_str)).unwrap() };
    let glob_rx = glob_pat.as_deref().and_then(glob_regex);
    let mut files = Vec::new();
    for raw_p in &paths { if let Ok(clean) = check_cli_privacy(raw_p) { let bp = Path::new(clean); collect_targets(bp, bp, glob_rx.as_ref(), &mut files); } }
    let (mut total_hits, mut per_file) = (0usize, Vec::new());
    for fp in files {
        let Ok(orig) = fs::read_to_string(&fp) else { continue };
        let hits = rx.find_iter(&orig).count();
        if hits == 0 { continue; }
        let fp_s = fp.to_string_lossy().into_owned();
        if !dry_run {
            let replaced = rx.replace_all(&orig, r_str.as_str()).into_owned();
            if fs::write(&fp, replaced.as_bytes()).is_err() { continue; }
            user_diff::record_edit_diff("Replace", &fp_s, &format!("{hits} replacement(s)"), &orig, &replaced);
        }
        total_hits += hits;
        per_file.push((fp_s, hits));
    }
    let lbl = if dry_run { "DRY-RUN" } else { "REPLACE" };
    let mut receipt = format!("{} {} replacement(s) across {} file(s)  ({} -> {})", badge(B_CYAN, "⇄", lbl), paint(GREEN, &total_hits.to_string()), per_file.len(), paint(RED, &format!("{p_str:?}")), paint(GREEN, &format!("{r_str:?}")));
    let bullet = if use_color() { paint(CYAN, "•") } else { "-".to_string() };
    for (f, h) in per_file.iter().take(5) { receipt.push_str(&format!("\n  {bullet} {} {}", fmt_path(f), paint(DIM, &format!("({h})")))); }
    if per_file.len() > 5 { receipt.push_str(&format!("\n  {}", paint(DIM, &format!("... (+{} more files)", per_file.len() - 5)))); }
    record_cli_metric("replace_in_files", 0, receipt.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{receipt}");
    0
}

