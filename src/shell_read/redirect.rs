use crate::fs_paths::{cli_display_path, short_fs_path};
use crate::shell_parse::GrepParsed;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

pub(super) fn sh_quote(s: &str) -> String {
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

fn push_str_flag(cmd: &mut String, opts: &Map<String, Value>, key: &str, flag: &str) {
    if let Some(v) = opts.get(key).and_then(Value::as_str) { cmd.push_str(&format!(" {flag} {}", sh_quote(v))); }
}

fn push_num_flag(cmd: &mut String, opts: &Map<String, Value>, key: &str, flag: &str) {
    if let Some(v) = opts.get(key).and_then(Value::as_u64) { cmd.push_str(&format!(" {flag} {v}")); }
}

fn cli_read_redirect(paths: &[String], opts: &Map<String, Value>, cwd: &Path) -> (String, String, Vec<String>) {
    let rels: Vec<String> = paths.iter().map(|p| cli_display_path(p, cwd)).collect();
    let tokens: Vec<String> = if rels.len() == 1 { vec![cli_slice_token(&rels[0], opts)] } else { rels.iter().map(|r| sh_quote(r)).collect() };
    let mut cmd = format!("ek read {}", tokens.join(" "));
    push_str_flag(&mut cmd, opts, "grep", "-g");
    push_num_flag(&mut cmd, opts, "context", "-C");
    push_str_flag(&mut cmd, opts, "json_path", "--json-path");
    let hint = if opts.is_empty() { " (or add --outline, :start-end, :-N, or -g '<pat>')" } else { "" };
    let batch = if opts.contains_key("grep") || opts.contains_key("json_path") { Vec::new() } else { tokens };
    (paths[0].clone(), format!("File CLI Routing: avoid raw shell cat/nl/head/tail/sed on workspace files — run `{cmd}`{hint}."), batch)
}

fn mcp_read_redirect(paths: &[String], opts: &Map<String, Value>, roots: &[PathBuf]) -> (String, String, Vec<String>) {
    let mut args = Map::new();
    if paths.len() > 1 { args.insert("files".into(), Value::Array(paths.iter().map(|p| Value::String(short_fs_path(p, roots))).collect())); }
    else { args.insert("file".into(), Value::String(short_fs_path(&paths[0], roots))); }
    for k in ["start_line", "end_line", "grep", "context", "json_path"] { if let Some(v) = opts.get(k) { args.insert(k.into(), v.clone()); } }
    let hint = if args.len() <= 1 { r#" (use "outline": true, "grep", or "start_line"/"end_line")"# } else { "" };
    (paths[0].clone(), format!("File MCP Pilot: avoid shell cat/nl/head/tail/sed on workspace files — use call_mcp_tool(ServerName='engineerkit_ek', ToolName='read', Arguments={}){hint}.", Value::Object(args)), Vec::new())
}

pub(super) fn build_read_redirect(paths: &[String], opts: &Map<String, Value>, cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> (String, String, Vec<String>) {
    if cli_mode { cli_read_redirect(paths, opts, cwd) } else { mcp_read_redirect(paths, opts, roots) }
}

fn cli_ls_command(dir: &str, opts: &Map<String, Value>, cwd: &Path) -> String {
    let mut c = format!("ek ls {}", sh_quote(&cli_display_path(dir, cwd)));
    push_str_flag(&mut c, opts, "grep", "-g");
    push_num_flag(&mut c, opts, "start_line", "-s");
    push_num_flag(&mut c, opts, "end_line", "-e");
    c
}

pub(super) fn build_ls_redirect(dirs: &[String], opts: &Map<String, Value>, cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> (String, String) {
    if cli_mode {
        let cmds: Vec<String> = dirs.iter().map(|d| cli_ls_command(d, opts, cwd)).collect();
        return (dirs[0].clone(), format!("File CLI Routing: avoid raw shell ls on workspace directories — run `{}`.", cmds.join(" && ")));
    }
    let mut args = Map::new();
    args.insert("dir".into(), Value::String(short_fs_path(&dirs[0], roots)));
    for k in ["start_line", "end_line", "grep"] { if let Some(v) = opts.get(k) { args.insert(k.into(), v.clone()); } }
    let extra = if dirs.len() > 1 { format!(" (call in parallel for {} dirs: {})", dirs.len(), dirs.iter().map(|d| short_fs_path(d, roots)).collect::<Vec<_>>().join(", ")) } else { String::new() };
    (dirs[0].clone(), format!("File MCP Pilot: avoid shell ls on workspace directories — use call_mcp_tool(ServerName='engineerkit_ek', ToolName='ls', Arguments={}){extra}.", Value::Object(args)))
}

fn cli_grep_reason(gp: GrepParsed, real: &str, cwd: &Path) -> String {
    let disp = cli_display_path(real, cwd);
    let mut c = format!("ek grep {} {}", sh_quote(&gp.pattern), sh_quote(&disp));
    if let Some(gl) = gp.glob { c.push_str(&format!(" -g {}", sh_quote(&gl))); }
    if gp.context > 0 { c.push_str(&format!(" -C {}", gp.context)); }
    if gp.files_only { c.push_str(" -l"); }
    if gp.fixed { c.push_str(" -F"); }
    format!("File CLI Routing: avoid raw shell rg/grep on workspace files — run `{c}`.")
}

fn mcp_grep_reason(gp: GrepParsed, real: &str, roots: &[PathBuf]) -> String {
    let mut g = Map::new();
    g.insert("dir".into(), Value::String(short_fs_path(real, roots)));
    g.insert("pattern".into(), Value::String(gp.pattern));
    if let Some(gl) = gp.glob { g.insert("glob".into(), Value::String(gl)); }
    if gp.context > 0 { g.insert("context".into(), gp.context.into()); }
    if gp.files_only { g.insert("files_only".into(), Value::Bool(true)); }
    if gp.fixed { g.insert("fixed_strings".into(), Value::Bool(true)); }
    format!("File MCP Pilot: avoid shell rg/grep on workspace files — use call_mcp_tool(ServerName='engineerkit_ek', ToolName='grep', Arguments={}).", json!(g))
}

pub(super) fn build_grep_reason(gp: GrepParsed, real: &str, cwd: &Path, roots: &[PathBuf], cli_mode: bool) -> String {
    if cli_mode { cli_grep_reason(gp, real, cwd) } else { mcp_grep_reason(gp, real, roots) }
}

#[cfg(test)]
mod tests;
