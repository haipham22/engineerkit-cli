use crate::fs_paths::{cli_display_path, resolve_in_roots, short_fs_path};
use crate::shell_parse::{parse_cat_nl, parse_grep_tokens, parse_head_tail, parse_jq_filter, parse_ls, parse_sed, shlex_split, split_chain_and_pipes};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn cmd_base(tok: &str) -> &str { tok.rsplit('/').next().unwrap_or(tok) }

fn sh_quote(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '-' | ':')) { return s.to_string(); }
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn cli_slice_token(rel: &str, opts: &Map<String, Value>) -> String {
    let (s, e, t) = (opts.get("start_line").and_then(Value::as_u64), opts.get("end_line").and_then(Value::as_u64), opts.get("tail_lines").and_then(Value::as_u64));
    let open_end = opts.get("open_end").and_then(Value::as_bool).unwrap_or(false);
    let spec = match (s, e, t) {
        (Some(a), Some(b), _) => format!("{rel}:{a}-{b}"),
        (Some(a), None, _) if open_end => format!("{rel}:{a}-"),
        (Some(a), None, _) => format!("{rel}:{a}-{}", a + 120),
        (None, Some(b), _) => format!("{rel}:1-{b}"),
        (None, None, Some(n)) => format!("{rel}:-{n}"),
        _ => rel.to_string(),
    };
    sh_quote(&spec)
}

fn build_read_redirect(paths: &[String], opts: &Map<String, Value>, cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> (String, String, Vec<String>) {
    if cli_mode {
        let rels: Vec<String> = paths.iter().map(|p| cli_display_path(p, cwd)).collect();
        let tokens: Vec<String> = if rels.len() == 1 { vec![cli_slice_token(&rels[0], opts)] } else { rels.iter().map(|r| sh_quote(r)).collect() };
        let mut cmd = format!("ek read {}", tokens.join(" "));
        if let Some(gp) = opts.get("grep").and_then(Value::as_str) { cmd.push_str(&format!(" -g {}", sh_quote(gp))); }
        if let Some(c) = opts.get("context").and_then(Value::as_u64) { cmd.push_str(&format!(" -C {c}")); }
        if let Some(jp) = opts.get("json_path").and_then(Value::as_str) { cmd.push_str(&format!(" --json-path {}", sh_quote(jp))); }
        let hint = if opts.is_empty() { " (or add --outline, :start-end, :-N, or -g '<pat>')" } else { "" };
        let batch = if opts.contains_key("grep") || opts.contains_key("json_path") { Vec::new() } else { tokens };
        return (paths[0].clone(), format!("File CLI Routing: avoid raw shell cat/nl/head/tail/sed on workspace files — run `{cmd}`{hint}."), batch);
    }
    let mut args = Map::new();
    if paths.len() > 1 { args.insert("files".into(), Value::Array(paths.iter().map(|p| Value::String(short_fs_path(p, roots))).collect())); }
    else { args.insert("file".into(), Value::String(short_fs_path(&paths[0], roots))); }
    for k in ["start_line", "end_line", "grep", "context", "json_path"] { if let Some(v) = opts.get(k) { args.insert(k.into(), v.clone()); } }
    let hint = if args.len() <= 1 { r#" (use "outline": true, "grep", or "start_line"/"end_line")"# } else { "" };
    (paths[0].clone(), format!("File MCP Pilot: avoid shell cat/nl/head/tail/sed on workspace files — use call_mcp_tool(ServerName='engineerkit_ek', ToolName='read', Arguments={}){hint}.", Value::Object(args)), Vec::new())
}

fn build_ls_redirect(dirs: &[String], opts: &Map<String, Value>, cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> (String, String) {
    if cli_mode {
        let cmds: Vec<String> = dirs.iter().map(|d| {
            let mut c = format!("ek ls {}", sh_quote(&cli_display_path(d, cwd)));
            if let Some(gp) = opts.get("grep").and_then(Value::as_str) { c.push_str(&format!(" -g {}", sh_quote(gp))); }
            if let Some(s) = opts.get("start_line").and_then(Value::as_u64) { c.push_str(&format!(" -s {s}")); }
            if let Some(e) = opts.get("end_line").and_then(Value::as_u64) { c.push_str(&format!(" -e {e}")); }
            c
        }).collect();
        return (dirs[0].clone(), format!("File CLI Routing: avoid raw shell ls on workspace directories — run `{}`.", cmds.join(" && ")));
    }
    let mut args = Map::new();
    args.insert("dir".into(), Value::String(short_fs_path(&dirs[0], roots)));
    for k in ["start_line", "end_line", "grep"] { if let Some(v) = opts.get(k) { args.insert(k.into(), v.clone()); } }
    let extra = if dirs.len() > 1 { format!(" (call in parallel for {} dirs: {})", dirs.len(), dirs.iter().map(|d| short_fs_path(d, roots)).collect::<Vec<_>>().join(", ")) } else { String::new() };
    (dirs[0].clone(), format!("File MCP Pilot: avoid shell ls on workspace directories — use call_mcp_tool(ServerName='engineerkit_ek', ToolName='ls', Arguments={}){extra}.", Value::Object(args)))
}

fn parse_read_source(tokens: &[String], cwd: &Path, roots: &[PathBuf]) -> Option<(Vec<String>, Map<String, Value>)> {
    match cmd_base(&tokens[0]) {
        "cat" | "nl" => parse_cat_nl(tokens, cwd, roots),
        "head" | "tail" => parse_head_tail(cmd_base(&tokens[0]), tokens, cwd, roots, false),
        "sed" => parse_sed(tokens, cwd, roots, false),
        _ => None,
    }
}

fn apply_pipe_stage(tokens: &[String], cwd: &Path, roots: &[PathBuf], opts: &mut Map<String, Value>) -> bool {
    let cmd = cmd_base(&tokens[0]);
    if matches!(cmd, "grep" | "rg") && !opts.contains_key("grep") {
        let Some(gp) = parse_grep_tokens(tokens) else { return false };
        if gp.files_only || !gp.pos.is_empty() { return false; }
        let pat = if gp.fixed { regex::escape(&gp.pattern) } else { gp.pattern };
        opts.insert("grep".into(), Value::String(pat));
        if gp.context > 0 { opts.insert("context".into(), gp.context.into()); }
        return true;
    }
    if cmd == "jq" && !["json_path", "grep", "start_line", "tail_lines", "end_line"].iter().any(|k| opts.contains_key(*k)) {
        let Some(jp) = parse_jq_filter(tokens) else { return false };
        opts.insert("json_path".into(), Value::String(jp));
        return true;
    }
    if matches!(cmd, "head" | "tail" | "sed") && !["grep", "start_line", "tail_lines", "json_path"].iter().any(|k| opts.contains_key(*k)) {
        let sub = if cmd == "sed" { parse_sed(tokens, cwd, roots, true) } else { parse_head_tail(cmd, tokens, cwd, roots, true) };
        let Some((_, sub_opts)) = sub else { return false };
        for (k, v) in sub_opts { opts.insert(k, v); }
        return true;
    }
    false
}

struct Hit { anchor: String, reason: String, targets: Vec<String>, batch_args: Vec<String>, kind: &'static str }

fn detect_pipeline(stages: &[Vec<String>], cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> Option<Hit> {
    if stages.len() == 1 {
        let toks = &stages[0];
        let cmd = cmd_base(&toks[0]);
        if cmd == "ls" {
            let dirs = parse_ls(toks, cwd, roots)?;
            let (anchor, reason) = build_ls_redirect(&dirs, &Map::new(), cwd, roots, cli_mode);
            return Some(Hit { anchor, reason, targets: dirs, batch_args: Vec::new(), kind: "ls" });
        }
        if cmd == "rm" && cli_mode {
            let (reason, rpaths) = crate::cli_delete::parse_shell_rm_redirect(toks, cwd, roots)?;
            return Some(Hit { anchor: rpaths[0].clone(), reason, targets: rpaths, batch_args: Vec::new(), kind: "rm" });
        }
        if toks.len() < 2 || !matches!(cmd, "cat" | "nl" | "head" | "tail" | "sed" | "rg" | "grep") { return None; }
        if matches!(cmd, "rg" | "grep") {
            let gp = parse_grep_tokens(toks)?;
            if gp.pos.len() > 1 { return None; }
            let raw_t = gp.pos.first().map(String::as_str).unwrap_or_else(|| cwd.to_str().unwrap_or("."));
            let real = resolve_in_roots(raw_t, cwd, roots)?;
            let reason = if cli_mode {
                let disp = cli_display_path(&real, cwd);
                let mut c = format!("ek grep {} {}", sh_quote(&gp.pattern), sh_quote(&disp));
                if let Some(gl) = gp.glob { c.push_str(&format!(" -g {}", sh_quote(&gl))); }
                if gp.context > 0 { c.push_str(&format!(" -C {}", gp.context)); }
                if gp.files_only { c.push_str(" -l"); }
                if gp.fixed { c.push_str(" -F"); }
                format!("File CLI Routing: avoid raw shell rg/grep on workspace files — run `{c}`.")
            } else {
                let mut g = Map::new();
                g.insert("dir".into(), Value::String(short_fs_path(&real, roots)));
                g.insert("pattern".into(), Value::String(gp.pattern));
                if let Some(gl) = gp.glob { g.insert("glob".into(), Value::String(gl)); }
                if gp.context > 0 { g.insert("context".into(), gp.context.into()); }
                if gp.files_only { g.insert("files_only".into(), Value::Bool(true)); }
                if gp.fixed { g.insert("fixed_strings".into(), Value::Bool(true)); }
                format!("File MCP Pilot: avoid shell rg/grep on workspace files — use call_mcp_tool(ServerName='engineerkit_ek', ToolName='grep', Arguments={}).", json!(g))
            };
            return Some(Hit { anchor: real, reason, targets: Vec::new(), batch_args: Vec::new(), kind: "grep" });
        }
        let (paths, opts) = parse_read_source(toks, cwd, roots)?;
        let (anchor, reason, batch_args) = build_read_redirect(&paths, &opts, cwd, roots, cli_mode);
        return Some(Hit { anchor, reason, targets: paths, batch_args, kind: "read" });
    }
    if cmd_base(&stages[0][0]) == "ls" {
        let dirs = parse_ls(&stages[0], cwd, roots)?;
        if dirs.len() != 1 { return None; }
        let mut opts = Map::new();
        for st in &stages[1..] { if !apply_pipe_stage(st, cwd, roots, &mut opts) || opts.contains_key("json_path") || opts.contains_key("tail_lines") { return None; } }
        let (anchor, reason) = build_ls_redirect(&dirs, &opts, cwd, roots, cli_mode);
        return Some(Hit { anchor, reason, targets: dirs, batch_args: Vec::new(), kind: "ls" });
    }
    let (paths, mut opts) = parse_read_source(&stages[0], cwd, roots)?;
    for st in &stages[1..] { if !apply_pipe_stage(st, cwd, roots, &mut opts) { return None; } }
    let (anchor, reason, batch_args) = build_read_redirect(&paths, &opts, cwd, roots, cli_mode);
    Some(Hit { anchor, reason, targets: paths, batch_args, kind: "read" })
}

pub fn detect_shell_fs_read(command: &str, cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> Option<(String, String)> {
    if command.is_empty() || roots.is_empty() { return None; }
    let chains = split_chain_and_pipes(command)?;
    let mut hits = Vec::new();
    for pipe_stages in chains {
        let mut stage_toks = Vec::with_capacity(pipe_stages.len());
        for st in pipe_stages {
            let toks = shlex_split(&st)?;
            if toks.is_empty() { return None; }
            stage_toks.push(toks);
        }
        if stage_toks.len() == 1 && matches!(cmd_base(&stage_toks[0][0]), "echo" | "printf" | "ek") { continue; }
        hits.push(detect_pipeline(&stage_toks, cwd, roots, cli_mode)?);
    }
    if hits.is_empty() { return None; }
    if hits.len() == 1 { let h = hits.into_iter().next()?; return Some((h.anchor, h.reason)); }
    let (all_ls, all_read) = (hits.iter().all(|h| h.kind == "ls"), hits.iter().all(|h| h.kind == "read"));
    let mut all_paths = Vec::new();
    for h in &hits { for p in &h.targets { if !all_paths.contains(p) { all_paths.push(p.clone()); } } }
    if all_ls && all_paths.len() >= 2 { all_paths.truncate(10); return Some(build_ls_redirect(&all_paths, &Map::new(), cwd, roots, cli_mode)); }
    if cli_mode && all_read && hits.iter().all(|h| !h.batch_args.is_empty()) {
        let mut bargs = Vec::new();
        for h in &hits { for a in &h.batch_args { if !bargs.contains(a) { bargs.push(a.clone()); } } }
        if bargs.len() >= 2 {
            bargs.truncate(10);
            return Some((hits[0].anchor.clone(), format!("File CLI Routing: avoid raw shell cat/nl/head/tail/sed on workspace files — run `ek read {}`.", bargs.join(" "))));
        }
    }
    if all_read && all_paths.len() >= 2 {
        all_paths.truncate(10);
        let (a, r, _) = build_read_redirect(&all_paths, &Map::new(), cwd, roots, cli_mode);
        return Some((a, r));
    }
    let h = hits.into_iter().next()?;
    Some((h.anchor, h.reason))
}
