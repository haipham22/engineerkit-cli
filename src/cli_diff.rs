use crate::cli_style::{paint, use_color, use_diff, BOLD, DIM, RESET};
use crate::cli_syntax::highlight_code_fg;
use std::env;
use std::path::Path;

// Exact muted dark-theme palette matching Claude Code UI (continuous row bg + syntax fg).
const ADD_BG: &str = "\x1b[48;2;43;56;38m";
const ADD_WRD_BG: &str = "\x1b[48;2;64;94;52m";
const ADD_GUT_FG: &str = "\x1b[38;2;152;195;121m";
const REM_BG: &str = "\x1b[48;2;64;35;41m";
const REM_WRD_BG: &str = "\x1b[48;2;108;46;56m";
const REM_GUT_FG: &str = "\x1b[38;2;224;108;117m";
const CTX_GUT_FG: &str = "\x1b[38;2;127;132;142m";

pub const PLUS_FG: &str = "\x1b[1;38;2;152;195;121m";
pub const MINUS_FG: &str = "\x1b[1;38;2;224;108;117m";
pub const DOT_GREEN: &str = "\x1b[38;2;152;195;121m";
pub const DOT_RED: &str = "\x1b[38;2;224;108;117m";

const ROW_COLS: usize = 108;
const CTX_LINES: usize = 3;

pub fn clean_rel_path(raw: &str) -> String {
    let p = Path::new(raw);
    if let Ok(cwd) = env::current_dir() {
        let rel_opt = p.strip_prefix(&cwd).ok().map(Path::to_path_buf).or_else(|| {
            let cp = std::fs::canonicalize(p).ok().or_else(|| {
                Some(std::fs::canonicalize(p.parent()?).ok()?.join(p.file_name()?))
            })?;
            let cc = std::fs::canonicalize(&cwd).unwrap_or(cwd);
            cp.strip_prefix(&cc).ok().map(Path::to_path_buf)
        });
        if let Some(rel) = rel_opt {
            let s = rel.to_string_lossy().replace('\\', "/");
            if !s.is_empty() { return s; }
        }
    }
    raw.trim_start_matches("./").replace('\\', "/")
}

fn clip_chars(s: &str, max_c: usize) -> (String, usize) {
    let clean = s.trim_end_matches('\r').replace('\t', "    ");
    let cnt = clean.chars().count();
    if cnt <= max_c {
        (clean, cnt)
    } else {
        let head: String = clean.chars().take(max_c.saturating_sub(3)).collect();
        (format!("{head}..."), max_c)
    }
}

pub fn claude_header(dot_color: &str, verb: &str, raw_path: &str, summary: &str) -> String {
    let rel = clean_rel_path(raw_path);
    if use_color() {
        format!("{dot_color}●{RESET} {BOLD}{verb}{RESET}(\x1b[4m{rel}\x1b[24m)\n  {DIM}⎿{RESET}  {summary}")
    } else {
        format!("{verb}({rel}): {summary}")
    }
}

pub fn claude_stat(added: usize, removed: usize) -> String {
    match (added > 0, removed > 0) {
        (true, true) => format!(
            "Added {} line{}, removed {} line{}",
            paint(BOLD, &added.to_string()), if added == 1 { "" } else { "s" },
            paint(BOLD, &removed.to_string()), if removed == 1 { "" } else { "s" },
        ),
        (true, false) => format!("Added {} line{}", paint(BOLD, &added.to_string()), if added == 1 { "" } else { "s" }),
        (false, true) => format!("Removed {} line{}", paint(BOLD, &removed.to_string()), if removed == 1 { "" } else { "s" }),
        (false, false) => paint(DIM, "No line changes"),
    }
}

fn render_code_with_peer(clipped: &str, peer: Option<&str>, row_bg: &str, wrd_bg: &str) -> String {
    if !use_color() { return clipped.to_string(); }
    let Some(p_raw) = peer else { return highlight_code_fg(clipped) };
    let (p_clip, _) = clip_chars(p_raw, ROW_COLS - 9);
    let (a, b): (Vec<char>, Vec<char>) = (clipped.chars().collect(), p_clip.chars().collect());
    let mut pre = 0usize;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] { pre += 1; }
    let mut suf = 0usize;
    while a.len().saturating_sub(suf) > pre && b.len().saturating_sub(suf) > pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf] { suf += 1; }
    let mid_end = a.len().saturating_sub(suf);
    if pre >= mid_end || (pre == 0 && suf == 0) {
        return highlight_code_fg(clipped);
    }
    let (s_pre, s_mid, s_suf): (String, String, String) = (a[..pre].iter().collect(), a[pre..mid_end].iter().collect(), a[mid_end..].iter().collect());
    format!("{}{wrd_bg}{}{row_bg}{}", highlight_code_fg(&s_pre), highlight_code_fg(&s_mid), highlight_code_fg(&s_suf))
}

fn fmt_diff_row(lineno: usize, sign: char, text: &str, peer: Option<&str>) -> String {
    let (clipped, vis) = clip_chars(text, ROW_COLS - 9);
    if !use_color() {
        return if sign == ' ' { format!("{lineno:>6}   {clipped}") } else { format!("{lineno:>6} {sign} {clipped}") };
    }
    if sign == ' ' {
        return format!("{CTX_GUT_FG}{lineno:>6}   {}{RESET}", highlight_code_fg(&clipped));
    }
    let (row_bg, wrd_bg, gut_fg) = if sign == '+' { (ADD_BG, ADD_WRD_BG, ADD_GUT_FG) } else { (REM_BG, REM_WRD_BG, REM_GUT_FG) };
    let code_s = render_code_with_peer(&clipped, peer, row_bg, wrd_bg);
    let pad = " ".repeat(ROW_COLS.saturating_sub(vis + 9));
    format!("{row_bg}{gut_fg}{lineno:>6} {sign} {code_s}{pad}{RESET}")
}

pub(crate) fn lcs_ops<'a>(rem: &[&'a str], add: &[&'a str], base_old: usize, base_new: usize) -> Vec<(char, usize, &'a str)> {
    let (m, n) = (rem.len(), add.len());
    let mut dp = vec![vec![0u16; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i][j] = if rem[i] == add[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
        }
    }
    let (mut i, mut j, mut ops) = (0usize, 0usize, Vec::new());
    while i < m || j < n {
        if i < m && j < n && rem[i] == add[j] {
            ops.push((' ', base_new + j + 1, add[j])); i += 1; j += 1;
        } else if i < m && (j == n || dp[i + 1][j] >= dp[i][j + 1]) {
            ops.push(('-', base_old + i + 1, rem[i])); i += 1;
        } else {
            ops.push(('+', base_new + j + 1, add[j])); j += 1;
        }
    }
    ops
}

pub fn render_hunk(before: &str, after: &str, max_changed: usize) -> String {
    if !use_diff() { return String::new(); }
    let (old_l, new_l): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let mut pre = 0usize;
    while pre < old_l.len() && pre < new_l.len() && old_l[pre] == new_l[pre] { pre += 1; }
    let mut suf = 0usize;
    while old_l.len().saturating_sub(suf) > pre && new_l.len().saturating_sub(suf) > pre && old_l[old_l.len() - 1 - suf] == new_l[new_l.len() - 1 - suf] { suf += 1; }
    let rem = &old_l[pre..old_l.len().saturating_sub(suf)];
    let add = &new_l[pre..new_l.len().saturating_sub(suf)];
    if rem.is_empty() && add.is_empty() { return String::new(); }
    let mut rows = Vec::new();
    for k in pre.saturating_sub(CTX_LINES)..pre {
        rows.push(fmt_diff_row(k + 1, ' ', old_l[k], None));
    }
    if rem.len().saturating_mul(add.len()) <= 62_500 {
        let ops = lcs_ops(rem, add, pre, pre);
        let (mut idx, mut shown, mut in_gap) = (0usize, 0usize, false);
        while idx < ops.len() {
            let (sgn, ln, txt) = ops[idx];
            if sgn == ' ' {
                let near = (idx.saturating_sub(CTX_LINES)..=(idx + CTX_LINES).min(ops.len() - 1)).any(|p| ops[p].0 != ' ');
                if near && shown < max_changed {
                    rows.push(fmt_diff_row(ln, ' ', txt, None));
                    in_gap = false;
                } else if !in_gap && shown > 0 && shown < max_changed {
                    rows.push(if use_color() { paint(DIM, "     ⋮") } else { "     ...".to_string() });
                    in_gap = true;
                }
                idx += 1;
            } else if sgn == '-' && idx + 1 < ops.len() && ops[idx + 1].0 == '+' && shown < max_changed {
                let (_, nln, ntxt) = ops[idx + 1];
                rows.push(fmt_diff_row(ln, '-', txt, Some(ntxt)));
                rows.push(fmt_diff_row(nln, '+', ntxt, Some(txt)));
                shown += 2; idx += 2; in_gap = false;
            } else {
                if shown < max_changed { rows.push(fmt_diff_row(ln, sgn, txt, None)); }
                shown += 1; idx += 1; in_gap = false;
            }
        }
        if shown > max_changed { rows.push(paint(DIM, &format!("       ... ({} more changed lines)", shown - max_changed))); }
    } else {
        let half = (max_changed / 2).max(1);
        for (i, &l) in rem.iter().take(half).enumerate() { rows.push(fmt_diff_row(pre + i + 1, '-', l, None)); }
        if rem.len() > half { rows.push(paint(DIM, &format!("       ... ({} more removed)", rem.len() - half))); }
        for (i, &l) in add.iter().take(half).enumerate() { rows.push(fmt_diff_row(pre + i + 1, '+', l, None)); }
        if add.len() > half { rows.push(paint(DIM, &format!("       ... ({} more added)", add.len() - half))); }
    }
    let end_old = old_l.len().saturating_sub(suf);
    let end_new = new_l.len().saturating_sub(suf);
    for off in 0..CTX_LINES.min(old_l.len().saturating_sub(end_old)) {
        rows.push(fmt_diff_row(end_new + off + 1, ' ', old_l[end_old + off], None));
    }
    rows.join("\n")
}

pub fn render_all_lines(content: &str, sign: char, max_lines: usize) -> String {
    if !use_diff() { return String::new(); }
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() { return String::new(); }
    let mut rows: Vec<String> = lines.iter().take(max_lines).enumerate().map(|(i, l)| fmt_diff_row(i + 1, sign, l, None)).collect();
    if lines.len() > max_lines { rows.push(paint(DIM, &format!("       ... ({sign}{} more lines)", lines.len() - max_lines))); }
    rows.join("\n")
}
