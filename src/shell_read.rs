mod redirect;

use crate::fs_paths::resolve_in_roots;
use crate::shell_parse::{parse_cat_nl, parse_grep_tokens, parse_head_tail, parse_jq_filter, parse_ls, parse_sed, shlex_split, split_chain_and_pipes};
use redirect::{build_grep_reason, build_ls_redirect, build_read_redirect};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

fn cmd_base(tok: &str) -> &str { tok.rsplit('/').next().unwrap_or(tok) }

fn has_any_key(opts: &Map<String, Value>, keys: &[&str]) -> bool { keys.iter().any(|k| opts.contains_key(*k)) }

fn parse_read_source(tokens: &[String], cwd: &Path, roots: &[PathBuf]) -> Option<(Vec<String>, Map<String, Value>)> {
    match cmd_base(&tokens[0]) {
        "cat" | "nl" => parse_cat_nl(tokens, cwd, roots),
        "head" | "tail" => parse_head_tail(cmd_base(&tokens[0]), tokens, cwd, roots, false),
        "sed" => parse_sed(tokens, cwd, roots, false),
        _ => None,
    }
}

fn apply_grep_stage(tokens: &[String], opts: &mut Map<String, Value>) -> bool {
    if opts.contains_key("grep") { return false; }
    let Some(gp) = parse_grep_tokens(tokens) else { return false };
    if gp.files_only || !gp.pos.is_empty() { return false; }
    let pat = if gp.fixed { regex::escape(&gp.pattern) } else { gp.pattern };
    opts.insert("grep".into(), Value::String(pat));
    if gp.context > 0 { opts.insert("context".into(), gp.context.into()); }
    true
}

fn apply_jq_stage(tokens: &[String], opts: &mut Map<String, Value>) -> bool {
    if has_any_key(opts, &["json_path", "grep", "start_line", "tail_lines", "end_line"]) { return false; }
    let Some(jp) = parse_jq_filter(tokens) else { return false };
    opts.insert("json_path".into(), Value::String(jp));
    true
}

fn apply_slice_stage(cmd: &str, tokens: &[String], cwd: &Path, roots: &[PathBuf], opts: &mut Map<String, Value>) -> bool {
    if has_any_key(opts, &["grep", "start_line", "tail_lines", "json_path"]) { return false; }
    let sub = if cmd == "sed" { parse_sed(tokens, cwd, roots, true) } else { parse_head_tail(cmd, tokens, cwd, roots, true) };
    let Some((_, sub_opts)) = sub else { return false };
    opts.extend(sub_opts);
    true
}

fn apply_pipe_stage(tokens: &[String], cwd: &Path, roots: &[PathBuf], opts: &mut Map<String, Value>) -> bool {
    let cmd = cmd_base(&tokens[0]);
    match cmd {
        "grep" | "rg" => apply_grep_stage(tokens, opts),
        "jq" => apply_jq_stage(tokens, opts),
        "head" | "tail" | "sed" => apply_slice_stage(cmd, tokens, cwd, roots, opts),
        _ => false,
    }
}

struct Hit { anchor: String, reason: String, targets: Vec<String>, batch_args: Vec<String>, kind: &'static str }

fn ls_hit(dirs: Vec<String>, opts: &Map<String, Value>, cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> Hit {
    let (anchor, reason) = build_ls_redirect(&dirs, opts, cwd, roots, cli_mode);
    Hit { anchor, reason, targets: dirs, batch_args: Vec::new(), kind: "ls" }
}

fn read_hit(paths: Vec<String>, opts: &Map<String, Value>, cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> Hit {
    let (anchor, reason, batch_args) = build_read_redirect(&paths, opts, cwd, roots, cli_mode);
    Hit { anchor, reason, targets: paths, batch_args, kind: "read" }
}

fn detect_grep(toks: &[String], cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> Option<Hit> {
    let gp = parse_grep_tokens(toks)?;
    if gp.pos.len() > 1 { return None; }
    let raw_t = gp.pos.first().map(String::as_str).unwrap_or_else(|| cwd.to_str().unwrap_or("."));
    let real = resolve_in_roots(raw_t, cwd, roots)?;
    let reason = build_grep_reason(gp, &real, cwd, roots, cli_mode);
    Some(Hit { anchor: real, reason, targets: Vec::new(), batch_args: Vec::new(), kind: "grep" })
}

fn detect_single(toks: &[String], cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> Option<Hit> {
    match cmd_base(&toks[0]) {
        "ls" => Some(ls_hit(parse_ls(toks, cwd, roots)?, &Map::new(), cwd, roots, cli_mode)),
        "rm" if cli_mode => {
            let (reason, rpaths) = crate::cli_delete::parse_shell_rm_redirect(toks, cwd, roots)?;
            Some(Hit { anchor: rpaths[0].clone(), reason, targets: rpaths, batch_args: Vec::new(), kind: "rm" })
        }
        _ if toks.len() < 2 => None,
        "rg" | "grep" => detect_grep(toks, cwd, roots, cli_mode),
        "cat" | "nl" | "head" | "tail" | "sed" => {
            let (paths, opts) = parse_read_source(toks, cwd, roots)?;
            Some(read_hit(paths, &opts, cwd, roots, cli_mode))
        }
        _ => None,
    }
}

fn detect_ls_pipeline(stages: &[Vec<String>], cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> Option<Hit> {
    let dirs = parse_ls(&stages[0], cwd, roots)?;
    if dirs.len() != 1 { return None; }
    let mut opts = Map::new();
    let ok = stages[1..].iter().all(|st| apply_pipe_stage(st, cwd, roots, &mut opts) && !has_any_key(&opts, &["json_path", "tail_lines"]));
    ok.then(|| ls_hit(dirs, &opts, cwd, roots, cli_mode))
}

fn detect_pipeline(stages: &[Vec<String>], cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> Option<Hit> {
    if stages.len() == 1 { return detect_single(&stages[0], cwd, roots, cli_mode); }
    if cmd_base(&stages[0][0]) == "ls" { return detect_ls_pipeline(stages, cwd, roots, cli_mode); }
    let (paths, mut opts) = parse_read_source(&stages[0], cwd, roots)?;
    let ok = stages[1..].iter().all(|st| apply_pipe_stage(st, cwd, roots, &mut opts));
    ok.then(|| read_hit(paths, &opts, cwd, roots, cli_mode))
}

fn tokenize_stages(stages: &[String]) -> Option<Vec<Vec<String>>> {
    stages.iter().map(|st| shlex_split(st).filter(|toks| !toks.is_empty())).collect()
}

fn dedup_strings<'a>(items: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in items { if !out.contains(s) { out.push(s.clone()); } }
    out
}

fn batch_read_redirect(hits: &[Hit]) -> Option<(String, String)> {
    if hits.iter().any(|h| h.batch_args.is_empty()) { return None; }
    let mut bargs = dedup_strings(hits.iter().flat_map(|h| h.batch_args.iter()));
    if bargs.len() < 2 { return None; }
    bargs.truncate(10);
    Some((hits[0].anchor.clone(), format!("File CLI Routing: avoid raw shell cat/nl/head/tail/sed on workspace files — run `ek read {}`.", bargs.join(" "))))
}

fn combine_hits(hits: Vec<Hit>, cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> Option<(String, String)> {
    if hits.len() <= 1 { return hits.into_iter().next().map(|h| (h.anchor, h.reason)); }
    let (all_ls, all_read) = (hits.iter().all(|h| h.kind == "ls"), hits.iter().all(|h| h.kind == "read"));
    let mut all_paths = dedup_strings(hits.iter().flat_map(|h| h.targets.iter()));
    if all_ls && all_paths.len() >= 2 { all_paths.truncate(10); return Some(build_ls_redirect(&all_paths, &Map::new(), cwd, roots, cli_mode)); }
    if let Some(batch) = (cli_mode && all_read).then(|| batch_read_redirect(&hits)).flatten() { return Some(batch); }
    if all_read && all_paths.len() >= 2 {
        all_paths.truncate(10);
        let (a, r, _) = build_read_redirect(&all_paths, &Map::new(), cwd, roots, cli_mode);
        return Some((a, r));
    }
    hits.into_iter().next().map(|h| (h.anchor, h.reason))
}

pub fn detect_shell_fs_read(command: &str, cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> Option<(String, String)> {
    if command.is_empty() || roots.is_empty() { return None; }
    let chains = split_chain_and_pipes(command)?;
    let mut hits = Vec::new();
    for pipe_stages in chains {
        let stage_toks = tokenize_stages(&pipe_stages)?;
        if stage_toks.len() == 1 && matches!(cmd_base(&stage_toks[0][0]), "echo" | "printf" | "ek") { continue; }
        hits.push(detect_pipeline(&stage_toks, cwd, roots, cli_mode)?);
    }
    combine_hits(hits, cwd, roots, cli_mode)
}

#[cfg(test)]
mod tests;
