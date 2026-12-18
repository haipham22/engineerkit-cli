use crate::cli_output::{check_cli_privacy, record_cli_metric};
use crate::cli_patch::{fail, validate_syntax};
use crate::cli_diff::{claude_header, claude_stat, DOT_GREEN, PLUS_FG};
use crate::cli_style::{consume_display_flag, fmt_bytes, paint, sep_dot, tip_line, use_diff, BOLD};
use crate::user_diff;
use serde_json::Value;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::time::Instant;

mod replace;
pub use replace::run_cli_replace;

const EDIT_USAGE: &str = "Usage: ek edit <file> --old '<old>' --new '<new>' [--diff|--no-diff] [--color|--no-color] | --json-stdin <<'EOF'";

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
    // never echo written content back: the caller just authored it; humans read diffs via the user_diff queue (`ek diff`)
    let mut receipt = if let Some(ref prev) = existed {
        let sum = format!("Overwrote {existed_lines} -> {n_lines} lines ({sz})");
        user_diff::record_edit_diff("Write", fpath, &sum, prev, &content);
        claude_header(DOT_GREEN, "Write", fpath, &sum)
    } else {
        user_diff::record_new_file_diff(fpath, &format!("Wrote {n_lines} line{} (+{n_lines}, {sz})", if n_lines == 1 { "" } else { "s" }), &content);
        let sum = format!("Wrote {} line{} ({}{}{sz})", paint(BOLD, &n_lines.to_string()), if n_lines == 1 { "" } else { "s" }, paint(PLUS_FG, &format!("+{n_lines}")), sep_dot());
        claude_header(DOT_GREEN, "Write", fpath, &sum)
    };
    if existed_lines >= 15 {
        receipt.push_str(&format!("\n{}", tip_line(&format!("overwrote {existed_lines}L file - prefer `ek patch` for targeted edits"))));
    }
    record_cli_metric("write_file", content.len(), receipt.len(), t0.elapsed().as_secs_f64() * 1000.0, false, Some(n_lines));
    println!("{receipt}");
    0
}

#[derive(Default)]
struct EditArgs { file: Option<String>, olds: Vec<String>, news: Vec<String>, json_stdin: bool }

/// Err(code) means exit immediately with that code (0 after --help).
fn parse_edit_args(args: &[String]) -> Result<EditArgs, i32> {
    let mut a = EditArgs::default();
    let mut i = 0usize;
    while i < args.len() {
        let has_val = i + 1 < args.len();
        match args[i].as_str() {
            "--old" | "--old-text" if has_val => { a.olds.push(args[i + 1].clone()); i += 2; }
            "--new" | "--new-text" if has_val => { a.news.push(args[i + 1].clone()); i += 2; }
            "--json-stdin" | "--spec-stdin" => { a.json_stdin = true; i += 1; }
            tok if consume_display_flag(tok) => i += 1,
            "-h" | "--help" => { println!("{EDIT_USAGE}"); return Err(0); }
            tok if !tok.starts_with('-') && a.file.is_none() => { a.file = Some(tok.to_string()); i += 1; }
            _ => i += 1,
        }
    }
    Ok(a)
}

/// First of two alias keys (snake_case, camelCase) as a string.
fn json_str<'a>(v: &'a Value, key: &str, alias: &str) -> Option<&'a str> {
    v.get(key).or_else(|| v.get(alias)).and_then(Value::as_str)
}

fn edits_from_json(raw: &str) -> Result<Vec<(String, String)>, i32> {
    let Ok(v) = serde_json::from_str::<Value>(raw) else { return fail(2, "invalid JSON on stdin") };
    if let Some(arr) = v.get("edits").and_then(Value::as_array) {
        return Ok(arr.iter().filter_map(|e| Some((
            json_str(e, "old_text", "oldText")?.to_string(),
            json_str(e, "new_text", "newText")?.to_string(),
        ))).collect());
    }
    let Some(o) = json_str(&v, "old_text", "oldText") else { return fail(2, "missing old_text") };
    Ok(vec![(o.to_string(), json_str(&v, "new_text", "newText").unwrap_or("").to_string())])
}

fn collect_edits(a: EditArgs) -> Result<Vec<(String, String)>, i32> {
    if a.json_stdin { return edits_from_json(&read_stdin_raw()); }
    if a.olds.is_empty() || a.olds.len() != a.news.len() {
        return fail(2, format!("ek edit requires matching --old and --new pairs (got {} --old, {} --new)", a.olds.len(), a.news.len()));
    }
    Ok(a.olds.into_iter().zip(a.news).collect())
}

#[derive(Default)]
struct EditStats { added: usize, removed: usize, max_old_l: usize }

fn apply_edits(content: &mut String, edits: &[(String, String)], fpath: &str) -> Result<EditStats, i32> {
    let mut st = EditStats::default();
    for (o, n) in edits {
        if !content.contains(o.as_str()) { return fail(1, format!("old_text not found in {fpath}")); }
        let ol = o.lines().count().max(1);
        st.max_old_l = st.max_old_l.max(ol);
        st.removed += ol;
        st.added += n.lines().count();
        *content = content.replacen(o.as_str(), n.as_str(), 1);
    }
    Ok(st)
}

fn edit_tip(fpath: &str, max_old_l: usize) -> Option<String> {
    if fpath.to_lowercase().ends_with(".json") { return Some(tip_line("prefer `ek patch-json <file> --set k=v` for JSON edits")); }
    (max_old_l >= 8).then(|| tip_line(&format!("old_text was {max_old_l}L - prefer `ek patch` for >=8L blocks")))
}

fn edit_file(mut a: EditArgs, t0: Instant) -> Result<(), i32> {
    let Some(raw_f) = a.file.take() else { return fail(2, "ek edit requires <file>") };
    let fpath = check_cli_privacy(&raw_f).or_else(|m| fail(2, m))?;
    let mut content = fs::read_to_string(fpath).or_else(|e| fail(1, format!("{fpath}: {e}")))?;
    let orig_len = content.len();
    let edits = collect_edits(a)?;
    let orig_content = (use_diff() || user_diff::is_queue_active()).then(|| content.clone());
    let st = apply_edits(&mut content, &edits, fpath)?;
    validate_syntax(fpath, &content).or_else(|e| fail(1, e))?;
    fs::write(fpath, &content).or_else(|e| fail(1, format!("write {fpath}: {e}")))?;
    let mut receipt = claude_header(DOT_GREEN, "Update", fpath, &claude_stat(st.added, st.removed));
    if let Some(ref before) = orig_content {
        user_diff::record_edit_diff("Update", fpath, &user_diff::plain_stat(st.added, st.removed), before, &content);
    }
    if let Some(tip) = edit_tip(fpath, st.max_old_l) { receipt.push_str(&format!("\n{tip}")); }
    record_cli_metric("edit_file", orig_len, receipt.len(), t0.elapsed().as_secs_f64() * 1000.0, false, Some(st.max_old_l));
    println!("{receipt}");
    Ok(())
}

pub fn run_cli_edit(args: &[String]) -> i32 {
    let t0 = Instant::now();
    parse_edit_args(args).and_then(|a| edit_file(a, t0)).map_or_else(|code| code, |()| 0)
}

#[cfg(test)]
mod tests;
