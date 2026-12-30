use crate::cli_diff::{claude_header, claude_stat, DOT_GREEN};
use crate::cli_output::{check_cli_privacy, record_cli_metric};
use crate::cli_style::{consume_display_flag, paint, DIM};
use crate::symbol_scope::has_syntax_error;
use crate::user_diff;
use serde_json::Value;
use std::fmt::Display;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

mod json;
pub use json::run_cli_patch_json;

const PATCH_USAGE: &str = "Usage: ek patch <file> --start '<line>' [--end '<line>'] [--near N] [--diff|--no-diff] [--text '...' | <<'EOF'] | --json '[...]'";

/// Prints "error: {msg}" to stderr and yields the exit code as Err.
pub(crate) fn fail<T>(code: i32, msg: impl Display) -> Result<T, i32> {
    eprintln!("error: {msg}");
    Err(code)
}

fn read_stdin_all() -> String {
    let mut s = String::new();
    let _ = io::stdin().read_to_string(&mut s);
    if let Some(stripped) = s.strip_suffix('\n') { stripped.to_string() } else { s }
}

/// None when python3 could not be run (syntax check skipped).
fn validate_python(content: &str) -> Option<Result<&'static str, String>> {
    let mut c = Command::new("python3").args(["-c", "import ast,sys; ast.parse(sys.stdin.read())"]).stdin(Stdio::piped()).stderr(Stdio::piped()).spawn().ok()?;
    if let Some(mut sin) = c.stdin.take() { let _ = io::Write::write_all(&mut sin, content.as_bytes()); }
    let out = c.wait_with_output().ok()?;
    if !out.status.success() { return Some(Err(format!("Python syntax error: {}", String::from_utf8_lossy(&out.stderr).trim()))); }
    Some(Ok("py-ast"))
}

pub fn validate_syntax(path: &str, content: &str) -> Result<&'static str, String> {
    let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    match ext.as_str() {
        "json" => serde_json::from_str::<Value>(content).map(|_| "json").map_err(|e| format!("JSON syntax error: {e}")),
        "py" | "pyi" => match has_syntax_error(path, content) {
            Some(false) => Ok("py-ts"),
            // tree-sitter can lag new Python syntax, so python3 stays the authority on a suspected error
            _ => validate_python(content).unwrap_or(Ok("ok")),
        },
        _ => Ok("ok"),
    }
}

fn find_anchor_line(lines: &[&str], anchor: &str, min_idx: usize, near: Option<usize>) -> Result<usize, String> {
    let needle = anchor.trim();
    if needle.is_empty() || needle.contains('\n') { return Err(format!("anchor must be a non-empty single line: {anchor:?}")); }
    let hits: Vec<usize> = (min_idx..lines.len()).filter(|&i| lines[i].trim() == needle || lines[i].contains(needle)).collect();
    if hits.is_empty() { return Err(format!("anchor not found after line {}: {needle:?}", min_idx + 1)); }
    if hits.len() == 1 { return Ok(hits[0]); }
    if let Some(target) = near.map(|n| n.saturating_sub(1)) {
        let mut s = hits.clone();
        s.sort_by_key(|&i| i.abs_diff(target));
        if s[0].abs_diff(target) < s[1].abs_diff(target) { return Ok(s[0]); }
    }
    let locs: Vec<String> = hits.iter().take(6).map(|i| format!("L{}", i + 1)).collect();
    Err(format!("ambiguous anchor {needle:?} matched {} lines ({}); pass --near <line>", hits.len(), locs.join(", ")))
}

struct PatchSpec { start: String, end: Option<String>, near: Option<usize>, new_text: String }

#[derive(Default)]
struct PatchArgs { file: Option<String>, start: Option<String>, end: Option<String>, near: Option<usize>, text: Option<String>, json: Option<String> }

/// Err(code) means exit immediately with that code (0 after --help).
fn parse_patch_args(args: &[String]) -> Result<PatchArgs, i32> {
    let mut a = PatchArgs::default();
    let mut i = 0usize;
    while i < args.len() {
        let has_val = i + 1 < args.len();
        let val = || args[i + 1].clone();
        match args[i].as_str() {
            "--start" | "--start-anchor" if has_val => { a.start = Some(val()); i += 2; }
            "--end" | "--end-anchor" if has_val => { a.end = Some(val()); i += 2; }
            "--near" | "--near-line" if has_val => { a.near = args[i + 1].parse().ok(); i += 2; }
            "--text" | "--new-text" if has_val => { a.text = Some(val()); i += 2; }
            "--json" if has_val => { a.json = Some(val()); i += 2; }
            "--stdin" | "-" => i += 1,
            tok if consume_display_flag(tok) => i += 1,
            "-h" | "--help" => { println!("{PATCH_USAGE}"); return Err(0); }
            tok if !tok.starts_with('-') && a.file.is_none() => { a.file = Some(tok.to_string()); i += 1; }
            _ => i += 1,
        }
    }
    Ok(a)
}

fn spec_from_value(v: Value) -> Option<PatchSpec> {
    Some(PatchSpec {
        start: v.get("start_anchor").or_else(|| v.get("start"))?.as_str()?.to_string(),
        end: v.get("end_anchor").or_else(|| v.get("end")).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from),
        near: v.get("near_line").or_else(|| v.get("near")).and_then(Value::as_u64).map(|n| n as usize),
        new_text: v.get("new_text").or_else(|| v.get("text"))?.as_str()?.to_string(),
    })
}

fn build_specs(a: PatchArgs) -> Result<Vec<PatchSpec>, i32> {
    let specs = match a.json {
        Some(js) => {
            let parsed: Value = serde_json::from_str(&js).or_else(|e| fail(2, format!("invalid --json: {e}")))?;
            parsed.as_array().cloned().unwrap_or_else(|| vec![parsed]).into_iter().filter_map(spec_from_value).collect()
        }
        None => {
            let Some(start) = a.start else { return fail(2, "ek patch requires --start '<anchor>' or --json") };
            vec![PatchSpec { start, end: a.end, near: a.near, new_text: a.text.unwrap_or_else(read_stdin_all) }]
        }
    };
    if specs.is_empty() { return fail(2, "no patch blocks provided"); }
    Ok(specs)
}

fn resolve_spec(refs: &[&str], sp: &PatchSpec) -> Result<(usize, usize), String> {
    let s_idx = find_anchor_line(refs, &sp.start, 0, sp.near)?;
    let e_idx = match sp.end.as_deref() {
        Some(ea) => find_anchor_line(refs, ea, s_idx, sp.near.map(|n| n.max(s_idx + 1)))?,
        None => s_idx,
    };
    Ok((s_idx, e_idx))
}

/// Resolved blocks sorted bottom-up, plus (replaced input lines, added lines).
type Resolved<'a> = (Vec<(usize, usize, &'a str)>, usize, usize);

fn split_lines(text: &str) -> Vec<&str> {
    if text.is_empty() { Vec::new() } else { text.strip_suffix('\n').unwrap_or(text).split('\n').collect() }
}

fn resolve_blocks<'a>(orig: &str, specs: &'a [PatchSpec]) -> Result<Resolved<'a>, i32> {
    let refs = split_lines(orig);
    let (mut blocks, mut input_lines, mut added_l) = (Vec::new(), 0usize, 0usize);
    for sp in specs {
        let (s_idx, e_idx) = resolve_spec(&refs, sp).or_else(|e| fail(1, e))?;
        if let Some(n) = (s_idx..=e_idx).find(|&n| refs[n].trim_end_matches('\r').contains('\r')) {
            return fail(1, format!("nothing was changed: line {} holds a carriage return (old Mac line ends?), so a patch would remove text around the anchor; use ek edit --old '<text>' --new '<text>'", n + 1));
        }
        input_lines += e_idx - s_idx + 1;
        added_l += sp.new_text.lines().count();
        blocks.push((s_idx, e_idx, sp.new_text.as_str()));
    }
    blocks.sort_by_key(|b| std::cmp::Reverse(b.0));
    if blocks.windows(2).any(|w| w[0].0 <= w[1].1) { return fail(1, "overlapping patch blocks"); }
    Ok((blocks, input_lines, added_l))
}

fn apply_blocks(orig: &str, blocks: Vec<(usize, usize, &str)>) -> String {
    let breaks = orig.matches('\n').count();
    let crlf = breaks > 0 && orig.matches("\r\n").count() == breaks;
    let text = if crlf { orig.replace("\r\n", "\n") } else { orig.to_string() };
    let mut lines: Vec<String> = split_lines(&text).into_iter().map(String::from).collect();
    for (s_idx, e_idx, new_t) in blocks {
        let own_end = if lines[e_idx].ends_with('\r') { "\r" } else { "" }; // only where the file mixes line ends
        lines.splice(s_idx..=e_idx, new_t.lines().map(|l| format!("{l}{own_end}")));
    }
    let mut updated = lines.join("\n");
    if orig.ends_with('\n') && !updated.is_empty() { updated.push('\n'); }
    if crlf { updated.replace('\n', "\r\n") } else { updated }
}

fn patch_file(a: PatchArgs, t0: Instant) -> Result<(), i32> {
    let Some(raw_f) = a.file.clone() else { return fail(2, "ek patch requires <file>") };
    let fpath = check_cli_privacy(&raw_f).or_else(|m| fail(2, m))?;
    let orig = fs::read_to_string(fpath).or_else(|e| fail(1, format!("{fpath}: {e}")))?;
    let specs = build_specs(a)?;
    let (blocks, input_lines, added_l) = resolve_blocks(&orig, &specs)?;
    let updated = apply_blocks(&orig, blocks);
    let syn = validate_syntax(fpath, &updated).or_else(|e| fail(1, e))?;
    fs::write(fpath, &updated).or_else(|e| fail(1, format!("write {fpath}: {e}")))?;
    let (plain, stat) = (user_diff::plain_stat(added_l, input_lines), claude_stat(added_l, input_lines));
    let (plain_sum, sum) = if syn == "ok" { (plain, stat) } else { (format!("{plain} (syntax:{syn})"), format!("{stat} {}", paint(DIM, &format!("(syntax:{syn})")))) };
    user_diff::record_edit_diff("Update", fpath, &plain_sum, &orig, &updated);
    let receipt = claude_header(DOT_GREEN, "Update", fpath, &sum);
    record_cli_metric("patch_anchor", orig.len(), receipt.len(), t0.elapsed().as_secs_f64() * 1000.0, false, Some(input_lines));
    println!("{receipt}");
    Ok(())
}

pub fn run_cli_patch(args: &[String]) -> i32 {
    let t0 = Instant::now();
    parse_patch_args(args).and_then(|a| patch_file(a, t0)).map_or_else(|code| code, |()| 0)
}

#[cfg(test)]
mod tests;
