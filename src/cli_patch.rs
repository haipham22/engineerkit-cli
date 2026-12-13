use crate::cli_diff::{claude_header, claude_stat, render_hunk, DOT_GREEN};
use crate::cli_output::{check_cli_privacy, record_cli_metric};
use crate::cli_style::{consume_display_flag, paint, sep_dot, DIM, GREEN, RED};
use crate::user_diff;
use serde_json::{Map, Value};
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

fn read_stdin_all() -> String {
    let mut s = String::new();
    let _ = io::stdin().read_to_string(&mut s);
    if let Some(stripped) = s.strip_suffix('\n') { stripped.to_string() } else { s }
}

pub fn validate_syntax(path: &str, content: &str) -> Result<&'static str, String> {
    let ext = Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    if ext == "json" {
        serde_json::from_str::<Value>(content).map_err(|e| format!("JSON syntax error: {e}"))?;
        return Ok("json");
    }
    if ext == "py" {
        if let Ok(mut c) = Command::new("python3").args(["-c", "import ast,sys; ast.parse(sys.stdin.read())"]).stdin(Stdio::piped()).stderr(Stdio::piped()).spawn() {
            if let Some(mut sin) = c.stdin.take() { let _ = io::Write::write_all(&mut sin, content.as_bytes()); }
            if let Ok(out) = c.wait_with_output() {
                if !out.status.success() { return Err(format!("Python syntax error: {}", String::from_utf8_lossy(&out.stderr).trim())); }
                return Ok("py-ast");
            }
        }
    }
    Ok("ok")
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

pub fn run_cli_patch(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let (mut file, mut s_anc, mut e_anc, mut near, mut text_opt, mut json_spec, mut i) =
        (None::<String>, None::<String>, None::<String>, None::<usize>, None::<String>, None::<String>, 0usize);
    while i < args.len() {
        match args[i].as_str() {
            "--start" | "--start-anchor" if i + 1 < args.len() => { s_anc = Some(args[i + 1].clone()); i += 2; }
            "--end" | "--end-anchor" if i + 1 < args.len() => { e_anc = Some(args[i + 1].clone()); i += 2; }
            "--near" | "--near-line" if i + 1 < args.len() => { near = args[i + 1].parse().ok(); i += 2; }
            "--text" | "--new-text" if i + 1 < args.len() => { text_opt = Some(args[i + 1].clone()); i += 2; }
            "--json" if i + 1 < args.len() => { json_spec = Some(args[i + 1].clone()); i += 2; }
            "--stdin" | "-" => { i += 1; }
            tok if consume_display_flag(tok) => { i += 1; }
            "-h" | "--help" => { println!("Usage: ek patch <file> --start '<line>' [--end '<line>'] [--near N] [--diff|--no-diff] [--text '...' | <<'EOF'] | --json '[...]'"); return 0; }
            tok if !tok.starts_with('-') && file.is_none() => { file = Some(tok.to_string()); i += 1; }
            _ => { i += 1; }
        }
    }
    let Some(raw_f) = file else { eprintln!("error: ek patch requires <file>"); return 2 };
    let fpath = match check_cli_privacy(&raw_f) { Ok(p) => p, Err(m) => { eprintln!("error: {m}"); return 2; } };
    let orig = match fs::read_to_string(fpath) { Ok(s) => s, Err(e) => { eprintln!("error: {fpath}: {e}"); return 1; } };
    let specs: Vec<PatchSpec> = if let Some(js) = json_spec {
        let parsed: Value = match serde_json::from_str(&js) { Ok(v) => v, Err(e) => { eprintln!("error: invalid --json: {e}"); return 2; } };
        parsed.as_array().cloned().unwrap_or_else(|| vec![parsed]).into_iter().filter_map(|v| Some(PatchSpec {
            start: v.get("start_anchor").or_else(|| v.get("start"))?.as_str()?.to_string(),
            end: v.get("end_anchor").or_else(|| v.get("end")).and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from),
            near: v.get("near_line").or_else(|| v.get("near")).and_then(Value::as_u64).map(|n| n as usize),
            new_text: v.get("new_text").or_else(|| v.get("text"))?.as_str()?.to_string(),
        })).collect()
    } else {
        let Some(sa) = s_anc else { eprintln!("error: ek patch requires --start '<anchor>' or --json"); return 2 };
        vec![PatchSpec { start: sa, end: e_anc, near, new_text: text_opt.unwrap_or_else(read_stdin_all) }]
    };
    if specs.is_empty() { eprintln!("error: no patch blocks provided"); return 2; }

    let mut lines: Vec<String> = orig.lines().map(String::from).collect();
    let (trail_nl, mut resolved, mut input_lines, mut added_l) = (orig.ends_with('\n'), Vec::new(), 0usize, 0usize);
    for sp in &specs {
        let refs: Vec<&str> = lines.iter().map(String::as_str).collect();
        let s_idx = match find_anchor_line(&refs, &sp.start, 0, sp.near) { Ok(x) => x, Err(e) => { eprintln!("error: {e}"); return 1; } };
        let e_idx = match sp.end.as_deref() {
            Some(ea) => match find_anchor_line(&refs, ea, s_idx, sp.near.map(|n| n.max(s_idx + 1))) { Ok(x) => x, Err(e) => { eprintln!("error: {e}"); return 1; } },
            None => s_idx,
        };
        input_lines += e_idx - s_idx + 1;
        added_l += if sp.new_text.is_empty() { 0 } else { sp.new_text.lines().count() };
        resolved.push((s_idx, e_idx, sp.new_text.as_str()));
    }
    resolved.sort_by(|a, b| b.0.cmp(&a.0));
    for i in 0..resolved.len().saturating_sub(1) {
        if resolved[i].0 <= resolved[i + 1].1 { eprintln!("error: overlapping patch blocks"); return 1; }
    }
    let _ = (resolved.last().unwrap().0 + 1, resolved.first().unwrap().1 + 1);
    for (s_idx, e_idx, new_t) in resolved {
        let rep: Vec<String> = if new_t.is_empty() { Vec::new() } else { new_t.lines().map(String::from).collect() };
        lines.splice(s_idx..=e_idx, rep);
    }
    let mut updated = lines.join("\n");
    if trail_nl && !updated.is_empty() { updated.push('\n'); }
    let syn = match validate_syntax(fpath, &updated) { Ok(s) => s, Err(e) => { eprintln!("error: {e}"); return 1; } };
    if let Err(e) = fs::write(fpath, &updated) { eprintln!("error: write {fpath}: {e}"); return 1; }
    let plain_sum = if syn == "ok" { user_diff::plain_stat(added_l, input_lines) } else { format!("{} (syntax:{syn})", user_diff::plain_stat(added_l, input_lines)) };
    user_diff::record_edit_diff("Update", fpath, &plain_sum, &orig, &updated);
    let sum = if syn == "ok" { claude_stat(added_l, input_lines) } else { format!("{} {}", claude_stat(added_l, input_lines), paint(DIM, &format!("(syntax:{syn})"))) };
    let mut receipt = claude_header(DOT_GREEN, "Update", fpath, &sum);
    let hunk = render_hunk(&orig, &updated, 24);
    if !hunk.is_empty() { receipt.push('\n'); receipt.push_str(&hunk); }
    record_cli_metric("patch_anchor", orig.len(), receipt.len(), t0.elapsed().as_secs_f64() * 1000.0, false, Some(input_lines));
    println!("{receipt}");
    0
}

fn split_dotted(raw: &str) -> Vec<String> {
    let mut t = raw.trim();
    if t.len() >= 2 && ((t.starts_with('"') && t.ends_with('"')) || (t.starts_with('\'') && t.ends_with('\''))) { t = &t[1..t.len() - 1]; }
    t.split('.').filter(|s| !s.is_empty()).map(String::from).collect()
}

fn set_dotted(root: &mut Map<String, Value>, keys: &[String], val: Value) {
    if keys.len() == 1 { root.insert(keys[0].clone(), val); return; }
    let entry = root.entry(keys[0].clone()).or_insert_with(|| Value::Object(Map::new()));
    if !entry.is_object() { *entry = Value::Object(Map::new()); }
    if let Some(sub) = entry.as_object_mut() { set_dotted(sub, &keys[1..], val); }
}

fn del_dotted(root: &mut Map<String, Value>, keys: &[String]) -> bool {
    if keys.is_empty() { return false; }
    if keys.len() == 1 { return root.remove(&keys[0]).is_some(); }
    root.get_mut(&keys[0]).and_then(Value::as_object_mut).is_some_and(|sub| del_dotted(sub, &keys[1..]))
}

pub fn run_cli_patch_json(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let (mut file, mut sets, mut dels, mut upd_json, mut del_json, mut i) = (None::<String>, Vec::new(), Vec::new(), None::<String>, None::<String>, 0usize);
    while i < args.len() {
        match args[i].as_str() {
            "--set" | "-s" if i + 1 < args.len() => { sets.push(args[i + 1].clone()); i += 2; }
            "--del" | "--delete-key" if i + 1 < args.len() => { dels.push(args[i + 1].clone()); i += 2; }
            "--updates" if i + 1 < args.len() => { upd_json = Some(args[i + 1].clone()); i += 2; }
            "--delete" if i + 1 < args.len() => { del_json = Some(args[i + 1].clone()); i += 2; }
            tok if consume_display_flag(tok) => { i += 1; }
            "-h" | "--help" => { println!("Usage: ek patch-json <file> [--set key=json_or_str ...] [--del key ...] [--updates '{{...}}'] [--diff|--no-diff]"); return 0; }
            tok if !tok.starts_with('-') && file.is_none() => { file = Some(tok.to_string()); i += 1; }
            _ => { i += 1; }
        }
    }
    let Some(raw_f) = file else { eprintln!("error: ek patch-json requires <file>"); return 2 };
    let fpath = match check_cli_privacy(&raw_f) { Ok(p) => p, Err(m) => { eprintln!("error: {m}"); return 2; } };
    let orig = match fs::read_to_string(fpath) { Ok(s) => s, Err(e) => { eprintln!("error: {fpath}: {e}"); return 1; } };
    let mut doc: Value = match serde_json::from_str(&orig) { Ok(v) => v, Err(e) => { eprintln!("error: invalid JSON in {fpath}: {e}"); return 1; } };
    let Some(obj) = doc.as_object_mut() else { eprintln!("error: root of {fpath} must be a JSON object"); return 1 };

    let mut preview = Vec::new();
    let mut updated_n = 0usize;
    if let Some(uj) = upd_json {
        let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&uj) else { eprintln!("error: --updates must be JSON object"); return 2 };
        for (k, v) in m { let ks = split_dotted(&k); if !ks.is_empty() { preview.push(paint(GREEN, &format!("  ~ {} = {}", ks.join("."), v))); set_dotted(obj, &ks, v); updated_n += 1; } }
    }
    for kv in sets {
        let Some((k, raw_v)) = kv.split_once('=') else { eprintln!("error: --set expects key=value: {kv}"); return 2 };
        let ks = split_dotted(k);
        let val = serde_json::from_str::<Value>(raw_v).unwrap_or_else(|_| Value::String(raw_v.to_string()));
        if !ks.is_empty() { preview.push(paint(GREEN, &format!("  ~ {} = {}", ks.join("."), val))); set_dotted(obj, &ks, val); updated_n += 1; }
    }
    let mut removed_n = 0usize;
    if let Some(dj) = del_json {
        if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&dj) {
            for item in arr { if let Some(s) = item.as_str() { let ks = split_dotted(s); if del_dotted(obj, &ks) { preview.push(paint(RED, &format!("  - {}", ks.join(".")))); removed_n += 1; } } }
        }
    }
    for dk in dels { let ks = split_dotted(&dk); if del_dotted(obj, &ks) { preview.push(paint(RED, &format!("  - {}", ks.join(".")))); removed_n += 1; } }

    let mut rendered = serde_json::to_string_pretty(&doc).unwrap_or_default();
    rendered.push('\n');
    if let Err(e) = fs::write(fpath, &rendered) { eprintln!("error: write {fpath}: {e}"); return 1; }
    user_diff::record_edit_diff("Update", fpath, &format!("updated {updated_n}, deleted {removed_n}"), &orig, &rendered);
    let sum = format!("updated {}{}deleted {}", paint(GREEN, &updated_n.to_string()), sep_dot(), paint(RED, &removed_n.to_string()));
    let mut receipt = claude_header(DOT_GREEN, "Update", fpath, &sum);
    for p in preview.iter().take(5) { receipt.push('\n'); receipt.push_str(p); }
    let hunk = render_hunk(&orig, &rendered, 16);
    if !hunk.is_empty() { receipt.push('\n'); receipt.push_str(&hunk); }
    record_cli_metric("patch_json", orig.len(), receipt.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{receipt}");
    0
}
