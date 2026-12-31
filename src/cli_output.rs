use crate::audit;
use crate::privacy;
use regex::Regex;
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

pub const DEFAULT_MAX_OUT: usize = 5500;
pub const TARGETED_MAX_OUT: usize = 7600;
pub const RAW_MAX_OUT: usize = 40000;

fn outline_rx() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?(?:fn|struct|enum|trait|impl|mod|def|class|function|interface|type|const|export\s+(?:default\s+)?(?:async\s+)?(?:function|class|const|interface|type))\s+[A-Za-z_][A-Za-z0-9_]*|^\s*#{1,3}\s+\S").unwrap()
    })
}

fn fnv1a_hex(text: &str) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in text.as_bytes() {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

pub fn write_tee(raw: &str) -> Option<PathBuf> {
    let dir = env::var("MCP_TOOL_HUB_TEE_DIR")
        .ok()
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| env::temp_dir().join("ek-mcp-tee"));
    fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{}.txt", &fnv1a_hex(raw)[..12]));
    if !path.exists() {
        fs::write(&path, raw).ok()?;
    }
    Some(path)
}

pub fn extract_outline(raw: &str, label: &str) -> String {
    use crate::cli_style::{badge, fmt_path, gutter, sep_dot, B_BLUE};
    let rx = outline_rx();
    let lines: Vec<&str> = raw.lines().collect();
    let mut hits = Vec::new();
    for (idx, line) in lines.iter().enumerate() {
        if rx.is_match(line) {
            let trimmed: String = line.trim_end().chars().take(120).collect();
            hits.push(format!("{} {trimmed}", gutter(idx + 1, 5)));
        }
    }
    let (hdr, p_disp, sep) = (badge(B_BLUE, "📖", "READ"), fmt_path(label), sep_dot());
    if hits.is_empty() {
        let preview: Vec<String> = lines.iter().take(30).enumerate().map(|(i, l)| format!("{} {l}", gutter(i + 1, 5))).collect();
        return format!("{hdr} {p_disp}  (outline{sep}{} lines, top {})\n{}", lines.len(), preview.len(), preview.join("\n"));
    }
    format!("{hdr} {p_disp}  (outline{sep}{} symbols in {} lines)\n{}", hits.len(), lines.len(), hits.join("\n"))
}

fn slice_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes { return s; }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) { end -= 1; }
    &s[..end]
}

/// `numbering` = (number of the first line, lines in the file) when `raw` is a file or a slice of it; without it the
/// lines are those of the output, and `-s`/`-e` would not lead to them.
pub fn condense_output(raw: &str, max_chars: usize, numbering: Option<(usize, usize)>) -> String {
    if raw.len() <= max_chars {
        return raw.to_string();
    }
    let lines: Vec<&str> = raw.lines().collect();
    if lines.len() <= 8 || lines[0].len() > max_chars {
        let tee = write_tee(raw).map(|p| format!(" | tee: {}", p.display())).unwrap_or_default();
        let head = slice_utf8_bytes(raw, max_chars);
        return format!("{head}\n... [{} bytes omitted{tee}]", raw.len().saturating_sub(head.len()));
    }
    let head_budget = (max_chars * 7) / 10;
    let tail_budget = max_chars.saturating_sub(head_budget);
    let (mut head_end, mut used) = (0usize, 0usize);
    while head_end < lines.len() && used + lines[head_end].len() < head_budget {
        used += lines[head_end].len() + 1;
        head_end += 1;
    }
    head_end = head_end.max(1);
    let (mut tail_start, mut t_used) = (lines.len(), 0usize);
    while tail_start > head_end && t_used + lines[tail_start - 1].len() < tail_budget {
        t_used += lines[tail_start - 1].len() + 1;
        tail_start -= 1;
    }
    let omitted_count = tail_start.saturating_sub(head_end);
    if omitted_count == 0 {
        return raw.to_string();
    }
    let rx = outline_rx();
    let (first, total) = numbering.unwrap_or((1, lines.len()));
    let mut syms = Vec::new();
    for (idx, line) in lines.iter().enumerate().take(tail_start).skip(head_end) {
        if rx.is_match(line) && syms.len() < 12 {
            let s: String = line.trim().chars().take(90).collect();
            syms.push(format!("  L{}: {s}", idx + first));
        }
    }
    let tee = write_tee(raw).map(|p| format!("tee: {}", p.display())).unwrap_or_default();
    let sym_block = if syms.is_empty() {
        " | ".to_string()
    } else {
        format!(" | omitted symbols:\n{}\n  -> ", syms.join("\n"))
    };
    let dropped = raw.len().saturating_sub(used + t_used);
    let (lo, hi) = (head_end + first, tail_start + first - 1);
    let (what, hint) = if numbering.is_some() { ("lines", format!("pass -s {lo}, -e {hi} or -g <pat>")) } else { ("output lines", "narrow the path or pattern".to_string()) };
    format!(
        "{}\n... [{what} {lo}..{hi} of {total} omitted ({dropped} chars dropped){sym_block}{tee} | {hint}] ...\n{}",
        lines[..head_end].join("\n"),
        lines[tail_start..].join("\n")
    )
}

pub fn select_json_path(raw: &str, dotted: &str) -> Result<String, String> {
    let root: Value = serde_json::from_str(raw).map_err(|e| format!("invalid JSON: {e}"))?;
    fn walk(cur: &Value, segs: &[&str]) -> Option<Value> {
        let Some((&first, rest)) = segs.split_first() else { return Some(cur.clone()) };
        if first == "*" {
            let arr = cur.as_array()?;
            let out: Vec<Value> = arr.iter().filter_map(|item| walk(item, rest)).collect();
            return Some(Value::Array(out));
        }
        if let Some(obj) = cur.as_object() {
            return walk(obj.get(first)?, rest);
        }
        if let (Some(arr), Ok(idx)) = (cur.as_array(), first.parse::<usize>()) {
            return walk(arr.get(idx)?, rest);
        }
        None
    }
    let clean = dotted.trim().trim_start_matches('.');
    let segs: Vec<&str> = if clean.is_empty() { Vec::new() } else { clean.split('.').collect() };
    let hit = walk(&root, &segs).ok_or_else(|| format!("json_path '{dotted}' not found"))?;
    match hit {
        Value::String(s) => Ok(s),
        other => serde_json::to_string_pretty(&other).map_err(|e| e.to_string()),
    }
}

pub fn check_cli_privacy(raw_path: &str) -> Result<&str, String> {
    // A file can really be called `APPROVED: minutes.md`; then the word is no approval.
    if privacy::has_approval_prefix(raw_path) && std::path::Path::new(raw_path).exists() {
        return check_cli_privacy(&format!("./{raw_path}")).map(|_| raw_path);
    }
    if !privacy::has_approval_prefix(raw_path) {
        if let Some(target) = privacy::sensitive_target(raw_path) {
            let link = if target == raw_path { String::new() } else { format!(", which '{raw_path}' leads to") };
            return Err(format!("Blocked sensitive file '{target}'{link}. Ask the user for permission first, then re-run with APPROVED:{raw_path}"));
        }
    }
    Ok(if privacy::has_approval_prefix(raw_path) { &raw_path["APPROVED:".len()..] } else { raw_path })
}

pub fn record_cli_metric(tool: &str, raw_chars: usize, out_chars: usize, exec_ms: f64, is_err: bool, input_lines: Option<usize>) {
    let mut row = json!({
        "ts": audit::now_sec_ms(), "server": "ek-cli", "tool": tool,
        "exec_ms": (exec_ms * 100.0).round() / 100.0,
        "raw_chars": raw_chars, "returned_chars": out_chars, "out_chars": out_chars,
        "saved_chars": raw_chars.saturating_sub(out_chars), "is_error": is_err,
    });
    if let (Some(il), Some(o)) = (input_lines, row.as_object_mut()) { o.insert("input_lines".into(), json!(il)); }
    audit::append_jsonl("hub-events.jsonl", &row);
}

#[cfg(test)]
mod tests;
