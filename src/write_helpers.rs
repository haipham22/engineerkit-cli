use crate::adapter::{self, NormalizedEvent};
use crate::fs_paths::realpath_soft;
use regex::Regex;
use serde_json::Value;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub const NAMING_GUIDANCE: &str = "## File naming guidance:\n\
- Skip this guidance if you are creating markdown or plain text files\n\
- Prefer kebab-case for JS/TS/Python/shell (.js, .ts, .py, .sh) with descriptive names\n\
- Respect language conventions: C#/Java/Kotlin/Swift use PascalCase (.cs, .java, .kt, .swift), Go/Rust use snake_case (.go, .rs)\n\
- Other languages: follow their ecosystem's standard naming convention\n\
- Goal: self-documenting names for LLM tools (Grep, Glob, Search)";

pub fn evaluate_descriptive_name(ev: &NormalizedEvent, cfg: &Value) -> Option<&'static str> {
    if ev.tool_name != "Write" || !adapter::is_hook_enabled(cfg, "descriptive-name") {
        return None;
    }
    Some(NAMING_GUIDANCE)
}

pub fn run_descriptive_name(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if !adapter::is_hook_enabled(&cfg, "descriptive-name") {
        return adapter::emit_allow(&ev, "descriptive_name.py", "PreToolUse", false, t0);
    }
    adapter::emit_allow_ctx(&ev, "descriptive_name.py", "PreToolUse", Some(NAMING_GUIDANCE), t0)
}

pub fn rel_inside_project(root: &Path, file_path: &str) -> Option<String> {
    if file_path.is_empty() {
        return None;
    }
    let abs = if Path::new(file_path).is_absolute() {
        PathBuf::from(file_path)
    } else {
        root.join(file_path)
    };
    let real_root = realpath_soft(root);
    let real_abs = realpath_soft(&abs);
    let rel = real_abs.strip_prefix(&real_root).ok().or_else(|| abs.strip_prefix(root).ok())?;
    let s = rel.to_string_lossy().replace('\\', "/");
    (!s.is_empty() && !s.starts_with("..")).then_some(s)
}

pub fn new_write_lines(tool_name: &str, tool_input: &Value, dedup_write: bool) -> Vec<String> {
    if tool_name == "Write" {
        let content = tool_input.get("content").and_then(Value::as_str).unwrap_or("");
        let fp = tool_input.get("file_path").and_then(Value::as_str).unwrap_or("");
        let old: HashSet<String> = fs::read_to_string(fp)
            .map(|s| s.lines().map(String::from).collect())
            .unwrap_or_default();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for ln in content.lines() {
            if !old.contains(ln) && (!dedup_write || seen.insert(ln.to_string())) {
                out.push(ln.to_string());
            }
        }
        return out;
    }
    if tool_name == "MultiEdit" {
        return tool_input
            .get("edits")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|e| e.get("new_string").and_then(Value::as_str))
                    .flat_map(str::lines)
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
    }
    tool_input
        .get("new_string")
        .and_then(Value::as_str)
        .unwrap_or("")
        .lines()
        .map(String::from)
        .collect()
}

pub fn glob_regex(pattern: &str) -> Option<Regex> {
    let chars: Vec<char> = pattern.chars().collect();
    let (mut out, mut i) = (String::from("^"), 0);
    while i < chars.len() {
        if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            out.push_str(".*");
            i += 2;
        } else if chars[i] == '*' {
            out.push_str("[^/]*");
            i += 1;
        } else {
            out.push_str(&regex::escape(&chars[i].to_string()));
            i += 1;
        }
    }
    out.push('$');
    Regex::new(&out).ok()
}

pub fn path_matches(patterns: &[String], rel: &str) -> bool {
    patterns.iter().any(|p| glob_regex(p).is_some_and(|rx| rx.is_match(rel)))
}

pub fn walk_files_rec(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut items: Vec<PathBuf> = entries.filter_map(|e| e.ok().map(|x| x.path())).collect();
    items.sort();
    for p in items {
        if p.is_dir() {
            walk_files_rec(&p, out);
        } else if p.is_file() {
            out.push(p);
        }
    }
}

#[cfg(test)]
mod tests;
