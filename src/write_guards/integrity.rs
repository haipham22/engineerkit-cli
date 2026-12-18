use super::{MOJIBAKE, PLACEHOLDERS, TEMPLATE_ZONES};
use serde_json::Value;

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF)
}

pub(super) struct IntegrityCfg { pub(super) enforce: bool, max_uffd: usize, dup_lines: usize, dup_min_len: usize, pub(super) cjk_max_ratio: f64 }

impl IntegrityCfg {
    pub(super) fn from(cfg: &Value) -> Self {
        let sec = cfg.get("integrity");
        let num = |k: &str, d: u64| sec.and_then(|s| s.get(k)).and_then(Value::as_u64).unwrap_or(d) as usize;
        let mode = sec.and_then(|s| s.get("mode")).and_then(Value::as_str).filter(|m| matches!(*m, "enforce" | "log-only")).unwrap_or("log-only");
        IntegrityCfg {
            enforce: mode == "enforce",
            max_uffd: num("max_uffd", 2),
            dup_lines: num("dup_lines", 3),
            dup_min_len: num("dup_min_len", 12),
            cjk_max_ratio: sec.and_then(|s| s.get("cjk_max_ratio")).and_then(Value::as_f64).unwrap_or(0.2),
        }
    }
}

/// Paths where {{PLACEHOLDER}} tokens are legitimate (templates, docs, scaffolds).
pub(super) fn is_placeholder_zone(rel: &str) -> bool {
    let low = rel.to_lowercase();
    let fname = low.rsplit('/').next().unwrap_or(&low);
    low.ends_with(".tmpl") || low.ends_with(".example") || TEMPLATE_ZONES.iter().any(|z| low.contains(z)) || fname.contains("template")
}

/// C1/C2/C4: per-line corruption rule (first match wins).
pub(super) fn line_rule(line: &str, ic: &IntegrityCfg, placeholder_zone: bool) -> Option<&'static str> {
    if line.chars().filter(|c| *c == '\u{FFFD}').count() >= ic.max_uffd { return Some("C1 replacement-char"); }
    if MOJIBAKE.iter().any(|b| line.contains(b)) { return Some("C2 mojibake"); }
    (!placeholder_zone && PLACEHOLDERS.iter().any(|p| line.contains(p))).then_some("C4 placeholder")
}

/// C3: every line that extends a run of >= dup_lines identical, non-trivial lines.
pub(super) fn duplicate_findings(lines: &[String], ic: &IntegrityCfg) -> Vec<(&'static str, String)> {
    let mut run_len = 1usize;
    let mut out = Vec::new();
    for w in lines.windows(2) {
        let same = w[1] == w[0] && w[1].trim().chars().count() >= ic.dup_min_len;
        run_len = if same { run_len + 1 } else { 1 };
        if run_len >= ic.dup_lines { out.push(("C3 duplicate-block", w[1].clone())); }
    }
    out
}

/// C5: a few CJK letters sprinkled into mostly non-CJK text; yields the first CJK-bearing line.
pub(super) fn mixed_script_finding(lines: &[String], max_ratio: f64) -> Option<String> {
    let (mut total, mut cjk, mut first_cjk) = (0usize, 0usize, None);
    for line in lines {
        let letters: Vec<char> = line.chars().filter(|c| c.is_alphabetic()).collect();
        let line_cjk = letters.iter().filter(|c| is_cjk(**c)).count();
        total += letters.len();
        cjk += line_cjk;
        if line_cjk > 0 && first_cjk.is_none() { first_cjk = Some(line.clone()); }
    }
    (total > 0 && cjk > 0 && (cjk as f64) / (total as f64) < max_ratio).then(|| first_cjk.unwrap_or_default())
}

#[cfg(test)]
mod tests;
