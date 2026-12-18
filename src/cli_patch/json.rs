use super::fail;
use crate::cli_diff::{claude_header, DOT_GREEN};
use crate::cli_output::{check_cli_privacy, record_cli_metric};
use crate::cli_style::{consume_display_flag, paint, sep_dot, GREEN, RED};
use crate::user_diff;
use serde_json::{Map, Value};
use std::fs;
use std::time::Instant;

const USAGE: &str = "Usage: ek patch-json <file> [--set key=json_or_str ...] [--del key ...] [--updates '{...}'] [--diff|--no-diff]";

#[derive(Default)]
struct JsonArgs { file: Option<String>, sets: Vec<String>, dels: Vec<String>, updates: Option<String>, delete: Option<String> }

/// Err(code) means exit immediately with that code (0 after --help).
fn parse_args(args: &[String]) -> Result<JsonArgs, i32> {
    let mut a = JsonArgs::default();
    let mut i = 0usize;
    while i < args.len() {
        let has_val = i + 1 < args.len();
        let val = || args[i + 1].clone();
        match args[i].as_str() {
            "--set" | "-s" if has_val => { a.sets.push(val()); i += 2; }
            "--del" | "--delete-key" if has_val => { a.dels.push(val()); i += 2; }
            "--updates" if has_val => { a.updates = Some(val()); i += 2; }
            "--delete" if has_val => { a.delete = Some(val()); i += 2; }
            tok if consume_display_flag(tok) => i += 1,
            "-h" | "--help" => { println!("{USAGE}"); return Err(0); }
            tok if !tok.starts_with('-') && a.file.is_none() => { a.file = Some(tok.to_string()); i += 1; }
            _ => i += 1,
        }
    }
    Ok(a)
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

#[derive(Default)]
struct Changes { preview: Vec<String>, updated: usize, removed: usize }

impl Changes {
    fn set(&mut self, obj: &mut Map<String, Value>, raw_key: &str, val: Value) {
        let ks = split_dotted(raw_key);
        if ks.is_empty() { return; }
        self.preview.push(paint(GREEN, &format!("  ~ {} = {}", ks.join("."), val)));
        set_dotted(obj, &ks, val);
        self.updated += 1;
    }

    fn del(&mut self, obj: &mut Map<String, Value>, raw_key: &str) {
        let ks = split_dotted(raw_key);
        if !del_dotted(obj, &ks) { return; }
        self.preview.push(paint(RED, &format!("  - {}", ks.join("."))));
        self.removed += 1;
    }
}

fn apply_all(obj: &mut Map<String, Value>, a: JsonArgs, ch: &mut Changes) -> Result<(), i32> {
    if let Some(uj) = a.updates {
        let Ok(Value::Object(m)) = serde_json::from_str::<Value>(&uj) else { return fail(2, "--updates must be JSON object") };
        for (k, v) in m { ch.set(obj, &k, v); }
    }
    for kv in &a.sets {
        let Some((k, raw_v)) = kv.split_once('=') else { return fail(2, format!("--set expects key=value: {kv}")) };
        let val = serde_json::from_str::<Value>(raw_v).unwrap_or_else(|_| Value::String(raw_v.to_string()));
        ch.set(obj, k, val);
    }
    if let Some(Ok(Value::Array(arr))) = a.delete.as_deref().map(serde_json::from_str::<Value>) {
        for s in arr.iter().filter_map(Value::as_str) { ch.del(obj, s); }
    }
    for dk in &a.dels { ch.del(obj, dk); }
    Ok(())
}

fn patch_json_file(mut a: JsonArgs, t0: Instant) -> Result<(), i32> {
    let Some(raw_f) = a.file.take() else { return fail(2, "ek patch-json requires <file>") };
    let fpath = check_cli_privacy(&raw_f).or_else(|m| fail(2, m))?;
    let orig = fs::read_to_string(fpath).or_else(|e| fail(1, format!("{fpath}: {e}")))?;
    let mut doc: Value = serde_json::from_str(&orig).or_else(|e| fail(1, format!("invalid JSON in {fpath}: {e}")))?;
    let Some(obj) = doc.as_object_mut() else { return fail(1, format!("root of {fpath} must be a JSON object")) };
    let mut ch = Changes::default();
    apply_all(obj, a, &mut ch)?;

    let mut rendered = serde_json::to_string_pretty(&doc).unwrap_or_default();
    rendered.push('\n');
    fs::write(fpath, &rendered).or_else(|e| fail(1, format!("write {fpath}: {e}")))?;
    user_diff::record_edit_diff("Update", fpath, &format!("updated {}, deleted {}", ch.updated, ch.removed), &orig, &rendered);
    let sum = format!("updated {}{}deleted {}", paint(GREEN, &ch.updated.to_string()), sep_dot(), paint(RED, &ch.removed.to_string()));
    let mut receipt = claude_header(DOT_GREEN, "Update", fpath, &sum);
    for p in ch.preview.iter().take(5) { receipt.push('\n'); receipt.push_str(p); }
    record_cli_metric("patch_json", orig.len(), receipt.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{receipt}");
    Ok(())
}

pub fn run_cli_patch_json(args: &[String]) -> i32 {
    let t0 = Instant::now();
    parse_args(args).and_then(|a| patch_json_file(a, t0)).map_or_else(|code| code, |()| 0)
}

#[cfg(test)]
mod tests;
