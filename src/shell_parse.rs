mod lexer;

use crate::fs_paths::{has_binary_ext, resolve_in_roots};
use regex::Regex;
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub use lexer::{shlex_split, split_chain_and_pipes};

const LS_SAFE_SHORT: &str = "laA1Fhp";
const LS_SAFE_LONG: &[&str] = &["--all", "--almost-all", "--human-readable", "--classify", "--color"];
const GREP_UNSUPPORTED: &[&str] = &["-v", "--invert-match", "-c", "--count", "-o", "--only-matching", "-P", "--pcre2", "-L", "--files-without-match", "-q", "--quiet", "--silent"];

fn ls_flag_ok(tok: &str) -> bool {
    if tok.starts_with("--") { return LS_SAFE_LONG.contains(&tok) || tok.starts_with("--color="); }
    tok[1..].chars().all(|c| LS_SAFE_SHORT.contains(c))
}

fn resolve_ls_dirs(raw_paths: Vec<String>, cwd: &Path, roots: &[PathBuf]) -> Option<Vec<String>> {
    let mut dirs = Vec::new();
    for raw in raw_paths {
        let real = resolve_in_roots(&raw, cwd, roots)?;
        if Path::new(&real).is_file() { return None; }
        if !dirs.contains(&real) { dirs.push(real); }
    }
    Some(dirs)
}

pub fn parse_ls(tokens: &[String], cwd: &Path, roots: &[PathBuf]) -> Option<Vec<String>> {
    let (mut raw_paths, mut after_dd) = (Vec::new(), false);
    for tok in &tokens[1..] {
        if after_dd { raw_paths.push(tok.clone()); }
        else if tok == "--" { after_dd = true; }
        else if tok.starts_with('-') && tok.len() > 1 { if !ls_flag_ok(tok) { return None; } }
        else { raw_paths.push(tok.clone()); }
    }
    if raw_paths.is_empty() { raw_paths.push(cwd.to_string_lossy().into_owned()); }
    if raw_paths.len() > 10 { return None; }
    resolve_ls_dirs(raw_paths, cwd, roots)
}

pub fn parse_cat_nl(tokens: &[String], cwd: &Path, roots: &[PathBuf]) -> Option<FileSlice> {
    let mut files = Vec::new();
    for tok in &tokens[1..] {
        if tok == "--" || (tok.starts_with('-') && files.is_empty()) { continue; }
        let real = resolve_in_roots(tok, cwd, roots)?;
        if has_binary_ext(&real) { return None; }
        files.push(real);
    }
    (1..=10).contains(&files.len()).then(|| (files, Map::new()))
}

type FileSlice = (Vec<String>, Map<String, Value>);

/// Shared tail of head/tail/sed parsing: stdin-only (when allowed) or exactly one non-binary file.
fn single_file_slice(files: &[String], opts: Map<String, Value>, allow_stdin: bool, cwd: &Path, roots: &[PathBuf]) -> Option<FileSlice> {
    if allow_stdin && files.is_empty() { return Some((Vec::new(), opts)); }
    if files.len() != 1 { return None; }
    let real = resolve_in_roots(&files[0], cwd, roots)?;
    (!has_binary_ext(&real)).then(|| (vec![real], opts))
}

fn is_unsupported_head_tail_flag(tok: &str) -> bool {
    matches!(tok, "-f" | "-F" | "--follow" | "-c" | "--bytes") || tok.starts_with("-c") || tok.starts_with("--bytes=") || tok.starts_with("--follow")
}

/// Line-count value carried by token `i` and how many tokens it consumes.
/// `Some(None)` = not a count flag (a file operand); `None` = unsupported flag.
fn head_tail_count_token(tokens: &[String], i: usize) -> Option<Option<(&str, usize)>> {
    static NUM_FLAG: OnceLock<Regex> = OnceLock::new();
    let rx_num = NUM_FLAG.get_or_init(|| Regex::new(r"^-(?:n)?\+?\d+$").unwrap());
    let tok = tokens[i].as_str();
    if matches!(tok, "-n" | "--lines") && i + 1 < tokens.len() { return Some(Some((tokens[i + 1].as_str(), 2))); }
    if rx_num.is_match(tok) { return Some(Some((tok.trim_start_matches(['-', 'n']), 1))); }
    if tok.starts_with('-') { return None; }
    Some(None)
}

/// Parses `[+]N` into (count >= 1, from_start).
fn parse_line_count(val: &str) -> Option<(usize, bool)> {
    let clean = val.strip_prefix('+').unwrap_or(val);
    if clean.is_empty() || !clean.chars().all(|c| c.is_ascii_digit()) { return None; }
    Some((clean.parse::<usize>().ok()?.max(1), val.starts_with('+')))
}

pub fn parse_head_tail(cmd: &str, tokens: &[String], cwd: &Path, roots: &[PathBuf], allow_stdin: bool) -> Option<FileSlice> {
    let (mut count, mut from_start, mut i, mut files) = (10usize, false, 1usize, Vec::new());
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if tok == "--" { files.extend_from_slice(&tokens[i + 1..]); break; }
        if is_unsupported_head_tail_flag(tok) { return None; }
        let Some((val, used)) = head_tail_count_token(tokens, i)? else { files.push(tokens[i].clone()); i += 1; continue; };
        i += used;
        (count, from_start) = parse_line_count(val)?;
    }
    let mut opts = Map::new();
    if cmd == "head" { opts.insert("start_line".into(), 1.into()); opts.insert("end_line".into(), count.into()); }
    else if from_start { opts.insert("start_line".into(), count.into()); opts.insert("open_end".into(), true.into()); }
    else { opts.insert("tail_lines".into(), count.into()); }
    single_file_slice(&files, opts, allow_stdin, cwd, roots)
}

pub fn parse_sed(tokens: &[String], cwd: &Path, roots: &[PathBuf], allow_stdin: bool) -> Option<FileSlice> {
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
    single_file_slice(&files, opts, allow_stdin, cwd, roots)
}

pub struct GrepParsed { pub pattern: String, pub glob: Option<String>, pub context: usize, pub files_only: bool, pub fixed: bool, pub pos: Vec<String> }

#[derive(Default)]
struct GrepScan { pat: Option<String>, glob: Option<String>, ctx: usize, fo: bool, fx: bool, pos: Vec<String> }

impl GrepScan {
    /// Consumes the option/operand at `i`; returns how many tokens it used, or None to reject.
    fn consume(&mut self, tokens: &[String], i: usize) -> Option<usize> {
        let tok = tokens[i].as_str();
        let arg = tokens.get(i + 1);
        match tok {
            "-e" | "--regexp" if arg.is_some() && self.pat.is_none() => { self.pat = arg.cloned(); Some(2) }
            "-g" | "--glob" | "--include" if arg.is_some() => { self.glob = arg.cloned(); Some(2) }
            "-C" | "--context" if arg.is_some_and(|a| a.chars().all(|c| c.is_ascii_digit())) => { self.ctx = arg?.parse::<usize>().ok()?.min(5); Some(2) }
            "-l" | "--files-with-matches" => { self.fo = true; Some(1) }
            "-F" | "--fixed-strings" => { self.fx = true; Some(1) }
            _ if tok.starts_with('-') && tok.len() > 1 => self.short_flags(&tok[1..]),
            _ => { self.pos.push(tokens[i].clone()); Some(1) }
        }
    }

    fn short_flags(&mut self, flags: &str) -> Option<usize> {
        if flags.chars().any(|c| "vcoPLq".contains(c)) { return None; }
        self.fo |= flags.contains('l');
        self.fx |= flags.contains('F');
        Some(1)
    }

    fn finish(mut self) -> Option<GrepParsed> {
        let pattern = match self.pat.take() {
            Some(p) => p,
            None if !self.pos.is_empty() => self.pos.remove(0),
            None => return None,
        };
        Some(GrepParsed { pattern, glob: self.glob, context: self.ctx, files_only: self.fo, fixed: self.fx, pos: self.pos })
    }
}

pub fn parse_grep_tokens(tokens: &[String]) -> Option<GrepParsed> {
    let (mut scan, mut i) = (GrepScan::default(), 1usize);
    while i < tokens.len() {
        let tok = tokens[i].as_str();
        if tok == "--" { scan.pos.extend_from_slice(&tokens[i + 1..]); break; }
        if GREP_UNSUPPORTED.contains(&tok) { return None; }
        i += scan.consume(tokens, i)?;
    }
    scan.finish()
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

#[cfg(test)]
mod tests;
