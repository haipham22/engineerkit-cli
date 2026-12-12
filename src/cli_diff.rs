use crate::cli_style::{paint, use_color, BOLD, DIM, RESET};

// Exact Claude Code dark-theme diff RGB palette.
const ADD_GUT: &str = "\x1b[48;2;71;88;74m\x1b[38;2;214;232;218m";
const ADD_ROW: &str = "\x1b[48;2;34;92;43m\x1b[38;2;235;248;238m";
const ADD_WRD: &str = "\x1b[48;2;56;166;96m\x1b[1;38;2;255;255;255m";
const REM_GUT: &str = "\x1b[48;2;105;72;77m\x1b[38;2;242;214;218m";
const REM_ROW: &str = "\x1b[48;2;122;41;54m\x1b[38;2;252;235;238m";
const REM_WRD: &str = "\x1b[48;2;179;89;107m\x1b[1;38;2;255;255;255m";
pub const PLUS_FG: &str = "\x1b[1;38;2;56;166;96m";
pub const MINUS_FG: &str = "\x1b[1;38;2;179;89;107m";
pub const DOT_GREEN: &str = "\x1b[1;38;2;22;163;74m";
pub const DOT_BLUE: &str = "\x1b[1;38;2;106;155;204m";
pub const DOT_RED: &str = "\x1b[1;38;2;220;38;38m";

const ROW_COLS: usize = 88;

fn clip_chars(s: &str, max_c: usize) -> (String, usize) {
    let clean = s.trim_end_matches('\r').replace('\t', "    ");
    let cnt = clean.chars().count();
    if cnt <= max_c {
        (clean, cnt)
    } else {
        let head: String = clean.chars().take(max_c.saturating_sub(1)).collect();
        (format!("{head}…"), max_c)
    }
}

pub fn claude_header(dot_color: &str, title: &str, tag: &str, path_disp: &str, summary: &str) -> String {
    format!("{} {}({path_disp}) {}\n{}{summary}", paint(dot_color, "●"), paint(BOLD, title), paint(DIM, &format!("[{tag}]")), paint(DIM, "  ⎿  "))
}

pub fn claude_stat(added: usize, removed: usize) -> String {
    match (added > 0, removed > 0) {
        (true, true) => format!(
            "Added {} line{}, removed {} line{} ({} {})",
            paint(BOLD, &added.to_string()), if added == 1 { "" } else { "s" },
            paint(BOLD, &removed.to_string()), if removed == 1 { "" } else { "s" },
            paint(PLUS_FG, &format!("+{added}")), paint(MINUS_FG, &format!("-{removed}")),
        ),
        (true, false) => format!("Added {} line{} ({})", paint(BOLD, &added.to_string()), if added == 1 { "" } else { "s" }, paint(PLUS_FG, &format!("+{added}"))),
        (false, true) => format!("Removed {} line{} ({})", paint(BOLD, &removed.to_string()), if removed == 1 { "" } else { "s" }, paint(MINUS_FG, &format!("-{removed}"))),
        (false, false) => paint(DIM, "No line changes"),
    }
}

fn paint_word_span(line: &str, other: Option<&str>, row_c: &str, wrd_c: &str) -> (String, usize) {
    let (clipped, vis_len) = clip_chars(line, ROW_COLS - 10);
    if !use_color() { return (clipped, vis_len); }
    let Some(peer) = other else { return (clipped, vis_len) };
    let (peer_clip, _) = clip_chars(peer, ROW_COLS - 10);
    let (a, b): (Vec<char>, Vec<char>) = (clipped.chars().collect(), peer_clip.chars().collect());
    let mut pre = 0usize;
    while pre < a.len() && pre < b.len() && a[pre] == b[pre] { pre += 1; }
    let mut suf = 0usize;
    while a.len().saturating_sub(suf) > pre && b.len().saturating_sub(suf) > pre && a[a.len() - 1 - suf] == b[b.len() - 1 - suf] { suf += 1; }
    let mid_end = a.len().saturating_sub(suf);
    if pre >= mid_end { return (clipped, vis_len); }
    let (s_pre, s_mid, s_suf): (String, String, String) = (a[..pre].iter().collect(), a[pre..mid_end].iter().collect(), a[mid_end..].iter().collect());
    (format!("{s_pre}{wrd_c}{s_mid}{RESET}{row_c}{s_suf}"), vis_len)
}

fn fmt_diff_row(lineno: usize, sign: char, text: &str, peer: Option<&str>) -> String {
    if sign == ' ' {
        let (c, _) = clip_chars(text, ROW_COLS - 10);
        return if use_color() { format!("    {DIM}{lineno:>4}   {c}{RESET}") } else { format!("    {lineno:>4}   {c}") };
    }
    let (gut_c, row_c, wrd_c) = if sign == '+' { (ADD_GUT, ADD_ROW, ADD_WRD) } else { (REM_GUT, REM_ROW, REM_WRD) };
    let (styled, vis) = paint_word_span(text, peer, row_c, wrd_c);
    if !use_color() { return format!("    {lineno:>4} {sign} {styled}"); }
    let pad = " ".repeat(ROW_COLS.saturating_sub(vis + 10));
    format!("    {gut_c}{lineno:>4} {RESET}{row_c} {sign} {styled}{pad}{RESET}")
}

fn lcs_ops<'a>(rem: &[&'a str], add: &[&'a str], base_old: usize, base_new: usize) -> Vec<(char, usize, &'a str)> {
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

pub fn render_hunk(before: &str, after: &str, max_each: usize) -> String {
    let (old_l, new_l): (Vec<&str>, Vec<&str>) = (before.lines().collect(), after.lines().collect());
    let mut pre = 0usize;
    while pre < old_l.len() && pre < new_l.len() && old_l[pre] == new_l[pre] { pre += 1; }
    let mut suf = 0usize;
    while old_l.len().saturating_sub(suf) > pre && new_l.len().saturating_sub(suf) > pre && old_l[old_l.len() - 1 - suf] == new_l[new_l.len() - 1 - suf] { suf += 1; }
    let rem = &old_l[pre..old_l.len().saturating_sub(suf)];
    let add = &new_l[pre..new_l.len().saturating_sub(suf)];
    if rem.is_empty() && add.is_empty() { return String::new(); }
    let mut rows = Vec::new();
    if pre > 0 { rows.push(fmt_diff_row(pre, ' ', old_l[pre - 1], None)); }
    if rem.len() <= 40 && add.len() <= 40 {
        let ops = lcs_ops(rem, add, pre, pre);
        let mut idx = 0usize;
        let mut changed_shown = 0usize;
        while idx < ops.len() {
            let (sgn, ln, txt) = ops[idx];
            if sgn == ' ' {
                let near_chg = (idx > 0 && ops[idx - 1].0 != ' ') || (idx + 1 < ops.len() && ops[idx + 1].0 != ' ');
                if near_chg && changed_shown < max_each * 2 { rows.push(fmt_diff_row(ln, ' ', txt, None)); }
                idx += 1;
            } else if sgn == '-' && idx + 1 < ops.len() && ops[idx + 1].0 == '+' && changed_shown < max_each * 2 {
                let (_, nln, ntxt) = ops[idx + 1];
                rows.push(fmt_diff_row(ln, '-', txt, Some(ntxt)));
                rows.push(fmt_diff_row(nln, '+', ntxt, Some(txt)));
                changed_shown += 2;
                idx += 2;
            } else {
                if changed_shown < max_each * 2 { rows.push(fmt_diff_row(ln, sgn, txt, None)); }
                changed_shown += 1;
                idx += 1;
            }
        }
        if changed_shown > max_each * 2 {
            rows.push(paint(DIM, &format!("         … ({} more changed lines)", changed_shown - max_each * 2)));
        }
    } else {
        for (i, &l) in rem.iter().take(max_each).enumerate() { rows.push(fmt_diff_row(pre + i + 1, '-', l, None)); }
        if rem.len() > max_each { rows.push(paint(DIM, &format!("         … ({} more removed)", rem.len() - max_each))); }
        for (i, &l) in add.iter().take(max_each).enumerate() { rows.push(fmt_diff_row(pre + i + 1, '+', l, None)); }
        if add.len() > max_each { rows.push(paint(DIM, &format!("         … ({} more added)", add.len() - max_each))); }
    }
    let ctx_after_old = old_l.len().saturating_sub(suf);
    if ctx_after_old < old_l.len() {
        rows.push(fmt_diff_row(new_l.len().saturating_sub(suf) + 1, ' ', old_l[ctx_after_old], None));
    }
    rows.join("\n")
}

pub fn render_all_lines(content: &str, sign: char, max_lines: usize) -> String {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() { return String::new(); }
    let mut rows: Vec<String> = lines.iter().take(max_lines).enumerate().map(|(i, l)| fmt_diff_row(i + 1, sign, l, None)).collect();
    if lines.len() > max_lines {
        rows.push(paint(DIM, &format!("         … ({sign}{} more lines)", lines.len() - max_lines)));
    }
    rows.join("\n")
}
