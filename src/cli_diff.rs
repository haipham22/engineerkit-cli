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
    let (pre, suf) = common_affix(&a, &b);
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

/// Lengths of the shared prefix and (non-overlapping) shared suffix of two slices.
pub(crate) fn common_affix<T: PartialEq>(a: &[T], b: &[T]) -> (usize, usize) {
    let pre = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let max_suf = a.len().min(b.len()) - pre;
    let suf = a.iter().rev().zip(b.iter().rev()).take(max_suf).take_while(|(x, y)| x == y).count();
    (pre, suf)
}

/// dp[i][j] = LCS length of rem[i..] and add[j..].
fn lcs_table(rem: &[&str], add: &[&str]) -> Vec<Vec<u16>> {
    let (m, n) = (rem.len(), add.len());
    let mut dp = vec![vec![0u16; n + 1]; m + 1];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i][j] = if rem[i] == add[j] { dp[i + 1][j + 1] + 1 } else { dp[i + 1][j].max(dp[i][j + 1]) };
        }
    }
    dp
}

pub(crate) fn lcs_ops<'a>(rem: &[&'a str], add: &[&'a str], base_old: usize, base_new: usize) -> Vec<(char, usize, &'a str)> {
    let (m, n) = (rem.len(), add.len());
    let dp = lcs_table(rem, add);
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

pub fn render_all_lines(content: &str, sign: char, max_lines: usize) -> String {
    if !use_diff() { return String::new(); }
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() { return String::new(); }
    let mut rows: Vec<String> = lines.iter().take(max_lines).enumerate().map(|(i, l)| fmt_diff_row(i + 1, sign, l, None)).collect();
    if lines.len() > max_lines { rows.push(paint(DIM, &format!("       ... ({sign}{} more lines)", lines.len() - max_lines))); }
    rows.join("\n")
}

#[cfg(test)]
mod tests;
