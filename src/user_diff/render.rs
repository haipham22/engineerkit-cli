use crate::cli_diff::{common_affix, lcs_ops};
use serde_json::Value;

const CTX_LINES: usize = 3;
const LCS_MAX_CELLS: usize = 40_000;

type Op<'a> = (char, usize, &'a str);

/// True when a changed op lies within CTX_LINES of ops[idx].
fn near_change(ops: &[Op], idx: usize) -> bool {
    let hi = idx.saturating_add(CTX_LINES).min(ops.len() - 1);
    (idx.saturating_sub(CTX_LINES)..=hi).any(|k| ops[k].0 != ' ')
}

fn push_lcs_rows(rows: &mut Vec<String>, ops: &[Op], max_changed: usize) {
    let (mut shown, mut in_gap) = (0usize, false);
    for (idx, &(sgn, _, txt)) in ops.iter().enumerate() {
        if sgn != ' ' {
            if shown < max_changed { rows.push(format!("{sgn}{txt}")); }
            shown += 1;
            in_gap = false;
        } else if near_change(ops, idx) && shown < max_changed {
            rows.push(format!(" {txt}"));
            in_gap = false;
        } else if !in_gap && shown > 0 && shown < max_changed {
            rows.push(" ...".to_string());
            in_gap = true;
        }
    }
    if shown > max_changed { rows.push(format!("... (+{} more changed lines)", shown - max_changed)); }
}

/// Fallback for huge hunks: first half-budget of removals, then of additions.
fn push_halves(rows: &mut Vec<String>, rem: &[&str], add: &[&str], max_changed: usize) {
    let half = (max_changed / 2).max(1);
    for (sign, part, what) in [('-', rem, "removed"), ('+', add, "added")] {
        rows.extend(part.iter().take(half).map(|l| format!("{sign}{l}")));
        if part.len() > half { rows.push(format!("... (+{} more {what})", part.len() - half)); }
    }
}

pub(super) fn build_unified_diff(before: &str, after: &str, max_changed: usize) -> String {
    let (old_l, new_l): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let (pre, suf) = common_affix(&old_l, &new_l);
    let (end_old, end_new) = (old_l.len() - suf, new_l.len() - suf);
    let (rem, add) = (&old_l[pre..end_old], &new_l[pre..end_new]);
    if rem.is_empty() && add.is_empty() { return String::new(); }
    let (ctx_pre, ctx_post) = (pre.saturating_sub(CTX_LINES), CTX_LINES.min(suf));
    let mut rows = vec![format!("@@ -{},{} +{},{} @@", ctx_pre + 1, (end_old - ctx_pre) + ctx_post, ctx_pre + 1, (end_new - ctx_pre) + ctx_post)];
    rows.extend(old_l[ctx_pre..pre].iter().map(|l| format!(" {l}")));
    if rem.len().saturating_mul(add.len()) <= LCS_MAX_CELLS {
        push_lcs_rows(&mut rows, &lcs_ops(rem, add, pre, pre), max_changed);
    } else {
        push_halves(&mut rows, rem, add, max_changed);
    }
    rows.extend(old_l[end_old..end_old + ctx_post].iter().map(|l| format!(" {l}")));
    rows.join("\n")
}

pub(super) fn build_all_lines_diff(content: &str, sign: char, max_lines: usize) -> String {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() { return String::new(); }
    let mut rows: Vec<String> = lines.iter().take(max_lines).map(|l| format!("{sign}{l}")).collect();
    if lines.len() > max_lines { rows.push(format!("... ({sign}{} more lines)", lines.len() - max_lines)); }
    rows.join("\n")
}

fn field<'a>(e: &'a Value, key: &str, default: &'a str) -> &'a str {
    e.get(key).and_then(Value::as_str).unwrap_or(default)
}

/// One queued entry as a markdown block (Antigravity) or plain text block.
pub(super) fn render_entry(e: &Value, is_md: bool) -> String {
    let (verb, path, summary, body) = (field(e, "verb", "Update"), field(e, "path", ""), field(e, "summary", ""), field(e, "body", ""));
    match (is_md, body.is_empty()) {
        (true, true) => format!("**{verb}** `{path}` ({summary})"),
        (true, false) => {
            let fence = if body.contains("```") { "````" } else { "```" };
            format!("**{verb}** `{path}` ({summary})\n{fence}diff\n{body}\n{fence}")
        }
        (false, true) => format!("{verb}({path}): {summary}"),
        (false, false) => format!("{verb}({path}): {summary}\n{body}"),
    }
}

#[cfg(test)]
mod tests;
