use crate::fs_paths::{has_binary_ext, resolve_in_roots};
use regex::Regex;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const LS_SAFE_SHORT: &str = "laA1Fhp";
const LS_SAFE_LONG: &[&str] = &["--all", "--almost-all", "--human-readable", "--classify", "--color"];
const GREP_UNSUPPORTED: &[&str] = &["-v", "--invert-match", "-c", "--count", "-o", "--only-matching", "-P", "--pcre2", "-L", "--files-without-match", "-q", "--quiet", "--silent"];

pub fn shlex_split(s: &str) -> Option<Vec<String>> {
    let (mut toks, mut cur, mut has_tok) = (Vec::new(), String::new(), false);
    let (mut sq, mut dq, mut esc) = (false, false, false);
    for ch in s.chars() {
        if esc { cur.push(ch); esc = false; has_tok = true; }
        else if sq { if ch == '\'' { sq = false; } else { cur.push(ch); } }
        else if dq {
            if ch == '"' { dq = false; }
            else if ch == '\\' { esc = true; }
            else { cur.push(ch); }
        } else if ch == '\\' { esc = true; has_tok = true; }
        else if ch == '\'' { sq = true; has_tok = true; }
        else if ch == '"' { dq = true; has_tok = true; }
        else if ch.is_whitespace() {
            if has_tok { toks.push(std::mem::take(&mut cur)); has_tok = false; }
        } else { cur.push(ch); has_tok = true; }
    }
    if sq || dq || esc { return None; }
    if has_tok { toks.push(cur); }
    Some(toks)
}

pub fn split_chain_and_pipes(cmd: &str) -> Option<Vec<Vec<String>>> {
    let bytes = cmd.as_bytes();
    let (mut chains, mut cur_pipe, mut start) = (Vec::new(), Vec::new(), 0);
    let (mut sq, mut dq, mut esc, mut i) = (false, false, false, 0);
    while i < bytes.len() {
        let ch = bytes[i];
        if esc { esc = false; }
        else if ch == b'\\' && !sq { esc = true; }
        else if ch == b'\'' && !dq { sq = !sq; }
        else if ch == b'"' && !sq { dq = !dq; }
        else if !sq && (ch == b'`' || (ch == b'$' && i + 1 < bytes.len() && bytes[i + 1] == b'(')) { return None; }
        else if !sq && !dq {
            if matches!(ch, b'>' | b'<' | b'\n') { return None; }
            if ch == b'|' {
                if i + 1 < bytes.len() && bytes[i + 1] == b'|' { return None; }
                cur_pipe.push(cmd[start..i].trim().to_string());
                start = i + 1;
            } else if ch == b';' || (ch == b'&' && i + 1 < bytes.len() && bytes[i + 1] == b'&') {
                cur_pipe.push(cmd[start..i].trim().to_string());
                chains.push(std::mem::take(&mut cur_pipe));
                if ch == b'&' { i += 1; }
                start = i + 1;
            } else if ch == b'&' { return None; }
        }
        i += 1;
    }
    if sq || dq || esc { return None; }
    cur_pipe.push(cmd[start..].trim().to_string());
    chains.push(cur_pipe);
    if chains.is_empty() || chains.len() > 6 || chains.iter().any(|p| p.is_empty() || p.len() > 3 || p.iter().any(String::is_empty)) {
        return None;
    }
    Some(chains)
}

pub fn parse_ls(tokens: &[String], cwd: &Path, roots: &[PathBuf]) -> Option<Vec<String>> {
    let (mut raw_paths, mut after_dd) = (Vec::new(), false);
    for tok in &tokens[1..] {
        if after_dd { raw_paths.push(tok.clone()); }
        else if tok == "--" { after_dd = true; }
        else if tok.starts_with("--") {
            if !LS_SAFE_LONG.contains(&tok.as_str()) && !tok.starts_with("--color=") { return None; }
        } else if tok.starts_with('-') && tok.len() > 1 {
            if !tok[1..].chars().all(|c| LS_SAFE_SHORT.contains(c)) { return None; }
        } else { raw_paths.push(tok.clone()); }
    }
    if raw_paths.is_empty() { raw_paths.push(cwd.to_string_lossy().into_owned()); }
    if raw_paths.len() > 10 { return None; }
    let mut dirs = Vec::new();
    for raw in raw_paths {
        let real = resolve_in_roots(&raw, cwd, roots)?;
        if Path::new(&real).is_file() { return None; }
        if !dirs.contains(&real) { dirs.push(real); }
    }
    Some(dirs)
}

pub fn parse_cat_nl(tokens: &[String], cwd: &Path, roots: &[PathBuf]) -> Option<(Vec<String>, Map<String, Value>)> {
    let mut files = Vec::new();
    for tok in &tokens[1..] {
        if tok == "--" || (tok.starts_with('-') && files.is_empty()) { continue; }
        let real = resolve_in_roots(tok, cwd, roots)?;
        if has_binary_ext(&real) { return None; }
        files.push(real);
    }
    (1..=10).contains(&files.len()).then(|| (files, Map::new()))
}

pub fn parse_head_tail(cmd: &str, tokens: &[String], cwd: &Path, roots: &[PathBuf], allow_stdin: bool) -> Option<(Vec<String>, Map<String, Value>)> {
    static NUM_FLAG: OnceLock<Regex> = OnceLock::new();
    let rx_num = NUM_FLAG.get_or_init(|| Regex::new(r"^-(?:n)?\+?\d+$").unwrap());
    let (mut count, mut from_start, mut i, mut files) = (10usize, false, 1usize, Vec::new());
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if tok == "--" { files.extend_from_slice(&tokens[i + 1..]); break; }
        if matches!(tok, "-f" | "-F" | "--follow" | "-c" | "--bytes") || tok.starts_with("-c") || tok.starts_with("--bytes=") || tok.starts_with("--follow") { return None; }
        let val = if matches!(tok, "-n" | "--lines") && i + 1 < tokens.len() { i += 2; tokens[i - 1].as_str() }
            else if rx_num.is_match(tok) { i += 1; tok.trim_start_matches(['-', 'n']) }
            else if tok.starts_with('-') { return None; }
            else { files.push(tokens[i].clone()); i += 1; continue; };
        let clean = val.strip_prefix('+').unwrap_or(val);
        if clean.is_empty() || !clean.chars().all(|c| c.is_ascii_digit()) { return None; }
        from_start = val.starts_with('+');
        count = clean.parse::<usize>().ok()?.max(1);
    }
    let mut opts = Map::new();
    if cmd == "head" { opts.insert("start_line".into(), 1.into()); opts.insert("end_line".into(), count.into()); }
    else if from_start { opts.insert("start_line".into(), count.into()); opts.insert("open_end".into(), true.into()); }
    else { opts.insert("tail_lines".into(), count.into()); }
    if allow_stdin && files.is_empty() { return Some((Vec::new(), opts)); }
    if files.len() != 1 { return None; }
    let real = resolve_in_roots(&files[0], cwd, roots)?;
    (!has_binary_ext(&real)).then(|| (vec![real], opts))
}

pub fn parse_sed(tokens: &[String], cwd: &Path, roots: &[PathBuf], allow_stdin: bool) -> Option<(Vec<String>, Map<String, Value>)> {
    static SED_RE: OnceLock<Regex> = OnceLock::new();
    let rx = SED_RE.get_or_init(|| Regex::new(r"^(\d+)(?:,(\d+))?p$").unwrap());
    let (mut quiet, mut expr, mut files, mut i) = (false, None::<&str>, Vec::new(), 1usize);
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if matches!(tok, "-n" | "--quiet" | "--silent") { quiet = true; }
        else if matches!(tok, "-ne" | "-en") && i + 1 < tokens.len() { quiet = true; expr = Some(&tokens[i + 1]); i += 1; }
        else if tok == "-e" && i + 1 < tokens.len() && expr.is_none() { expr = Some(&tokens[i + 1]); i += 1; }
        else if tok.starts_with('-') { return None; }
        else if expr.is_none() { expr = Some(tok); }
        else { files.push(tokens[i].clone()); }
        i += 1;
    }
    if !quiet { return None; }
    let cap = rx.captures(expr?.trim())?;
    let lo = cap.get(1)?.as_str().parse::<usize>().ok()?.max(1);
    let hi = cap.get(2).and_then(|m| m.as_str().parse::<usize>().ok()).unwrap_or(lo).max(lo);
    let mut opts = Map::new();
    opts.insert("start_line".into(), lo.into());
    opts.insert("end_line".into(), hi.into());
    if allow_stdin && files.is_empty() { return Some((Vec::new(), opts)); }
    if files.len() != 1 { return None; }
    let real = resolve_in_roots(&files[0], cwd, roots)?;
    (!has_binary_ext(&real)).then(|| (vec![real], opts))
}

pub struct GrepParsed { pub pattern: String, pub glob: Option<String>, pub context: usize, pub files_only: bool, pub fixed: bool, pub pos: Vec<String> }

pub fn parse_grep_tokens(tokens: &[String]) -> Option<GrepParsed> {
    let (mut pat, mut glob, mut ctx, mut fo, mut fx, mut pos, mut i) = (None, None, 0usize, false, false, Vec::new(), 1usize);
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if tok == "--" { pos.extend_from_slice(&tokens[i + 1..]); break; }
        if GREP_UNSUPPORTED.contains(&tok) { return None; }
        if matches!(tok, "-e" | "--regexp") && i + 1 < tokens.len() && pat.is_none() { pat = Some(tokens[i + 1].clone()); i += 2; }
        else if matches!(tok, "-g" | "--glob" | "--include") && i + 1 < tokens.len() { glob = Some(tokens[i + 1].clone()); i += 2; }
        else if matches!(tok, "-C" | "--context") && i + 1 < tokens.len() && tokens[i + 1].chars().all(|c| c.is_ascii_digit()) { ctx = tokens[i + 1].parse::<usize>().ok()?.min(5); i += 2; }
        else if matches!(tok, "-l" | "--files-with-matches") { fo = true; i += 1; }
        else if matches!(tok, "-F" | "--fixed-strings") { fx = true; i += 1; }
        else if tok.starts_with('-') && tok.len() > 1 {
            if tok[1..].chars().any(|c| "vcoPLq".contains(c)) { return None; }
            fo |= tok[1..].contains('l'); fx |= tok[1..].contains('F'); i += 1;
        } else { pos.push(tokens[i].clone()); i += 1; }
    }
    if pat.is_none() { if pos.is_empty() { return None; } pat = Some(pos.remove(0)); }
    Some(GrepParsed { pattern: pat?, glob, context: ctx, files_only: fo, fixed: fx, pos })
}

pub fn parse_jq_filter(tokens: &[String]) -> Option<String> {
    static JQ_RE: OnceLock<Regex> = OnceLock::new();
    let rx = JQ_RE.get_or_init(|| Regex::new(r"^\.[A-Za-z0-9_.\[\]]+$").unwrap());
    let mut expr: Option<&str> = None;
    for tok in &tokens[1..] {
        if matches!(tok.as_str(), "-r" | "--raw-output" | "-c" | "--compact-output" | "-M" | "--monochrome-output") { continue; }
        if tok.starts_with('-') || expr.is_some() { return None; }
        expr = Some(tok);
    }
    let e = expr?;
    rx.is_match(e).then(|| e.replace("[]", ".*").trim_start_matches('.').to_string())
}
