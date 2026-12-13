use crate::adapter::{self, NormalizedEvent, Runtime};
use crate::fs_bypass::{
    check_or_mark_redirect, consume_native_prefix_quota, has_error_lease, has_prompt_bypass,
    has_transcript_mcp_error, mark_session_pilot_ready, record_bypass, session_is_pilot_ready,
    strip_native_prefix,
};
use crate::fs_paths::{
    cli_display_path, discover_filesystem_roots, is_archive_path, is_under, realpath_soft, short_fs_path, BINARY_EXTS,
};
use crate::metrics_tap;
use crate::shell_read::detect_shell_fs_read;
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::Instant;

fn is_cli_mode(cfg: &Value) -> bool {
    cfg.get("fileRoutingMode").and_then(Value::as_str) != Some("mcp")
}

fn effective_roots(ev: &NormalizedEvent, cli_mode: bool) -> Vec<PathBuf> {
    let mut roots = discover_filesystem_roots();
    if roots.is_empty() && cli_mode {
        let real_cwd = realpath_soft(&ev.cwd);
        if real_cwd.is_dir() { roots.push(real_cwd); }
    }
    roots
}

fn session_cheatsheet(roots: &[PathBuf], cwd: &Path, cli_mode: bool) -> String {
    let joined = roots.iter().map(|r| r.to_string_lossy().into_owned()).collect::<Vec<_>>().join(", ");
    let real_cwd = realpath_soft(cwd);
    let rel_cwd = if roots.iter().any(|r| is_under(&real_cwd, r)) { short_fs_path(&real_cwd.to_string_lossy(), roots) } else { String::new() };
    let prefix = if !rel_cwd.is_empty() && rel_cwd != "." { format!("{rel_cwd}/") } else { String::new() };
    let ex_dir = if !rel_cwd.is_empty() && rel_cwd != "." { rel_cwd.as_str() } else { "." };
    if cli_mode {
        return format!(
            "## Fast File CLI Routing (`ek` — native Rust CLI, inline-safe, zero MCP overhead)\n\
             For text/code files under `{joined}`, ALWAYS run `ek` CLI subcommands via `run_command` (pass `cwd`-relative paths like `src/app.py`; NEVER use built-in `read_file`/`edit_file`/`write_file` or raw shell `cat`/`nl`/`head`/`tail`/`sed`/`grep`/`rg`/`ls`/`rm`):\n\
             - **List / sort files**: `ek ls . [-R] [--sort name|lines|size|mtime] [-r] [-g '<regex>']` (replaces `ls`, `find | sort`, `wc -l | sort -nr`); `ek sort [file] [-u|-n|-h|-r|-k <col>|-t <sep>|-w]` (atomic in-place `-w`)\n\
             - **Search content**: `ek grep 'foo|bar' . -g '*.py' -C 1` (or `-l` files-only, `-F` fixed, `-i`; never raw `grep`/`rg`)\n\
             - **Read / Orient / Slice / Tail / Batch / Archive**: `ek read src/app.py --outline`, `ek read src/app.py:40-200`, `ek read docs/PRD.md:-10` (or `--tail 10` for last N lines; never raw `cat`/`head`/`tail`/`sed`), `ek read src/app.py -g 'pat' -C 2`, `ek read a.md:-5 b.md:-8`, `ek read pkg.json --json-path scripts.test`, or `ek read archive.zip --entry path`\n\
             - **Inline-safe caps**: outputs auto-condense at 5,500–7,600 bytes with omitted symbol index + `/tmp/ek-mcp-tee/<hash>.txt` tee\n\
             - **Block edit (>=8 lines — default)**: `ek patch src/app.py --near 42 --start 'def foo(' --end 'return bar' <<'EOF'\\n...new block...\\nEOF` (atomic syntax check + 1-line receipt)\n\
             - **JSON / multi-file edit**: `ek patch-json pkg.json --set 'a.b=1' --del 'x.y'`; `ek replace 'oldName' 'newName' src -g '*.ts'`\n\
             - **Small / multi-hunk edit (<=8 lines, repeatable) / New / Delete**: `ek edit src/app.py --old 'x = 1' --new 'x = 2' [--old 'y = 1' --new 'y = 2']`; `ek write src/new.py <<'EOF'\\n...\\nEOF`; `ek rm src/old.py`\n\
             - **Prefer over native file tools**: for any non-interactive change use `ek edit`/`ek patch` instead of the `Edit` tool and `ek write` instead of `Write` (~-40% update tokens, 1-line receipts; measured 625t vs 1097t cost-eq per edit); reserve native `Edit`/`Write` only for interactive tool-loop iterations"
        );
    }
    format!(
        "## Fast File MCP Routing (Antigravity Pilot — flat tools, inline-safe)\n\
         For text/code files under `{joined}`, use `call_mcp_tool` on `ServerName: \"engineerkit_ek\"`:\n\
         - **List**: `ToolName: \"ls\"`, `Arguments: {{\"dir\":\"{ex_dir}\"}}`\n\
         - **Search**: `ToolName: \"grep\"`, `Arguments: {{\"dir\":\"{ex_dir}\",\"pattern\":\"foo|bar\"}}`\n\
         - **Read**: `ToolName: \"read\"`, `Arguments: {{\"file\":\"{prefix}src/app.py\",\"outline\":true}}`\n\
         - **Edit**: `ToolName: \"patch\"` (>=8L), `ToolName: \"patch_json\"` (.json), `ToolName: \"replace\"`, `ToolName: \"edit\"` (<=8L), `ToolName: \"write\"`"
    )
}

fn is_exempt(ev: &NormalizedEvent, target_path: &str, roots: &[PathBuf]) -> bool {
    if target_path.is_empty() || roots.is_empty() { return true; }
    if ev.raw_args.get("ArtifactMetadata").is_some_and(|v| !v.is_null() && v.as_bool() != Some(false)) { return true; }
    let real = realpath_soft(Path::new(target_path));
    let (raw_norm, real_norm) = (target_path.replace('\\', "/"), real.to_string_lossy().replace('\\', "/"));
    if raw_norm.contains("/.gemini/") || real_norm.contains("/.gemini/") { return true; }
    if !ev.artifact_dir.is_empty() && is_under(&real, &realpath_soft(Path::new(&ev.artifact_dir))) { return true; }
    if ev.tool_name == "Read" && !is_archive_path(&real_norm) {
        let low = real_norm.to_lowercase();
        if BINARY_EXTS.iter().any(|ext| low.ends_with(ext)) { return true; }
    }
    !roots.iter().any(|r| is_under(&real, r))
}

fn redirect_reason(ev: &NormalizedEvent, target_path: &str, roots: &[PathBuf], cli_mode: bool) -> String {
    let short = if cli_mode { cli_display_path(target_path, &ev.cwd) } else { short_fs_path(target_path, roots) };
    if cli_mode {
        if ev.tool_name == "Read" {
            if is_archive_path(target_path) {
                return format!("File CLI Routing: run `ek read '{short}'` via `run_command` (omit `--entry` to list members, or pass `--entry '<member>'`).");
            }
            let s = ev.raw_args.get("StartLine").and_then(Value::as_i64);
            let e = ev.raw_args.get("EndLine").and_then(Value::as_i64);
            if s.is_some() || e.is_some() {
                let range = match (s, e) { (Some(a), Some(b)) => format!("{a}-{b}"), (Some(a), None) => format!("{a}-{}", a + 120), (None, Some(b)) => format!("1-{b}"), _ => String::new() };
                return format!("File CLI Routing: run `ek read '{short}:{range}'` via `run_command`.");
            }
            return format!("File CLI Routing: run `ek read '{short}' --outline` (or `ek read '{short}:1-120'`, `ek read '{short}:-20'`, `ek read '{short}' -g '<pat>'`) via `run_command`.");
        }
        if matches!(ev.tool_name.as_str(), "Edit" | "MultiEdit") {
            if target_path.to_lowercase().ends_with(".json") {
                return format!("File CLI Routing: run `ek patch-json '{short}' --set 'key=value'` via `run_command` for JSON edits.");
            }
            let mut cands = Vec::new();
            if let Some(t) = ev.raw_args.get("Target").or_else(|| ev.raw_args.get("old_string")).and_then(Value::as_str) { cands.push(t); }
            if let Some(arr) = ev.raw_args.get("Edits").and_then(Value::as_array) {
                for item in arr { if let Some(t) = item.get("Target").and_then(Value::as_str) { cands.push(t); } }
            }
            let sample = cands.into_iter().max_by_key(|s| s.len()).unwrap_or("");
            let non_empty: Vec<&str> = sample.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
            if sample.lines().count() >= 8 && non_empty.len() >= 2 {
                let sa: String = non_empty[0].chars().take(70).collect();
                let ea: String = non_empty[non_empty.len() - 1].chars().take(70).collect();
                return format!("File CLI Routing: large block edit (>=8 lines) — run `ek patch '{short}' --start {:?} --end {:?} <<'EOF' ... EOF` via `run_command`.", sa, ea);
            }
            return format!("File CLI Routing: run `ek edit '{short}' --old '...' --new '...' [--old '...' --new '...']` (<=8 lines) or `ek patch '{short}' --start '...' --end '...' <<'EOF' ... EOF` (>=8 lines) via `run_command`.");
        }
        return format!("File CLI Routing: run `ek write '{short}' <<'EOF' ... EOF` via `run_command`.");
    }
    if ev.tool_name == "Read" {
        let mut r = Map::new();
        r.insert("file".into(), Value::String(short));
        let (s, e) = (ev.raw_args.get("StartLine").and_then(Value::as_i64), ev.raw_args.get("EndLine").and_then(Value::as_i64));
        if s.is_some() || e.is_some() {
            r.insert("start_line".into(), json!(s.unwrap_or(1)));
            if let Some(end) = e { r.insert("end_line".into(), json!(end)); }
        }
        return format!("File MCP Pilot: use call_mcp_tool(ServerName='engineerkit_ek', ToolName='read', Arguments={}).", Value::Object(r));
    }
    if matches!(ev.tool_name.as_str(), "Edit" | "MultiEdit") {
        if target_path.to_lowercase().ends_with(".json") {
            return format!("File MCP Pilot: use call_mcp_tool(ServerName='engineerkit_ek', ToolName='patch_json', Arguments={}) for JSON edits.", json!({"file": short, "updates": {}}));
        }
        return format!("File MCP Pilot: use call_mcp_tool(ServerName='engineerkit_ek', ToolName='patch', Arguments={}).", json!({"file": short, "start_anchor": "...", "end_anchor": "...", "new_text": "..."}));
    }
    format!("File MCP Pilot: use call_mcp_tool(ServerName='engineerkit_ek', ToolName='write', Arguments={}).", json!({"file": short, "text": "..."}))
}

pub enum FsRouteOutcome { Allow, OverwritePath(String), Block(String) }

pub fn compact_cli_reminder(ev: &NormalizedEvent, cfg: &Value) -> Option<&'static str> {
    if ev.runtime != Runtime::Antigravity || !adapter::is_hook_enabled(cfg, "ek-mcp-fs-router") || !is_cli_mode(cfg) || !session_is_pilot_ready(&ev.session_id) {
        return None;
    }
    Some("Reminder (`ek` File CLI Routing): use `ek ls [-R --sort lines|size|mtime]`, `ek grep`, `ek read <f>[:start-end|:-N|--outline]`, `ek sort [-u -w]`, `ek edit`, `ek patch`, `ek patch-json`, `ek write`, `ek rm` via `run_command` — never built-in `read_file`/`edit_file`/`write_file` or raw `cat`/`head`/`tail`/`sed`/`grep`/`ls`.")
}

pub fn session_start_text(ev: &NormalizedEvent, cfg: &Value) -> Option<String> {
    if !adapter::is_hook_enabled(cfg, "ek-mcp-fs-router") { return None; }
    let cli_mode = is_cli_mode(cfg);
    let roots = effective_roots(ev, cli_mode);
    if roots.is_empty() { return None; }
    if !ev.session_id.is_empty() { mark_session_pilot_ready(&ev.session_id); }
    Some(session_cheatsheet(&roots, &ev.cwd, cli_mode))
}

pub fn evaluate_fs_router(payload: &Value, ev: &NormalizedEvent, cfg: &Value) -> FsRouteOutcome {
    if !adapter::is_hook_enabled(cfg, "ek-mcp-fs-router") || !session_is_pilot_ready(&ev.session_id) {
        return FsRouteOutcome::Allow;
    }
    let cli_mode = is_cli_mode(cfg);
    let roots = effective_roots(ev, cli_mode);
    if ev.tool_name == "Bash" {
        let cmd = ev.tool_input.get("command").and_then(Value::as_str).unwrap_or("");
        let Some((target_real, reason)) = detect_shell_fs_read(cmd, &ev.cwd, &roots, cli_mode) else { return FsRouteOutcome::Allow };
        if has_prompt_bypass(payload) { record_bypass(&ev.session_id, "user_prompt", "Bash", &target_real); return FsRouteOutcome::Allow; }
        if !cli_mode && (has_error_lease() || has_transcript_mcp_error(&ev.transcript_path)) { record_bypass(&ev.session_id, "error_lease", "Bash", &target_real); return FsRouteOutcome::Allow; }
        if check_or_mark_redirect(&ev.session_id, "Bash", &target_real) { record_bypass(&ev.session_id, "retry_same_path", "Bash", &target_real); return FsRouteOutcome::Allow; }
        return FsRouteOutcome::Block(reason);
    }
    let raw_path_arg = ev.raw_args.get("Path").and_then(Value::as_str).unwrap_or("");
    if let Some(stripped) = strip_native_prefix(raw_path_arg) {
        let full = if Path::new(&stripped).is_absolute() { stripped } else { ev.cwd.join(stripped).to_string_lossy().into_owned() };
        let exempt = is_exempt(ev, &full, &roots);
        let fault_or_user = has_prompt_bypass(payload) || (!cli_mode && (has_error_lease() || has_transcript_mcp_error(&ev.transcript_path)));
        if exempt || fault_or_user || consume_native_prefix_quota(&ev.session_id) {
            if !exempt { record_bypass(&ev.session_id, "native_prefix", &ev.tool_name, &full); }
            return FsRouteOutcome::OverwritePath(full);
        }
        return FsRouteOutcome::Block(format!("File Routing: /__native__ 1-shot escape exhausted — do not chain /__native__. {}", redirect_reason(ev, &full, &roots, cli_mode)));
    }
    let target_path = ev.tool_input.get("file_path").and_then(Value::as_str).unwrap_or("");
    if is_exempt(ev, target_path, &roots) { return FsRouteOutcome::Allow; }
    if has_prompt_bypass(payload) { record_bypass(&ev.session_id, "user_prompt", &ev.tool_name, target_path); return FsRouteOutcome::Allow; }
    if !cli_mode && (has_error_lease() || has_transcript_mcp_error(&ev.transcript_path)) { record_bypass(&ev.session_id, "error_lease", &ev.tool_name, target_path); return FsRouteOutcome::Allow; }
    let real_str = realpath_soft(Path::new(target_path)).to_string_lossy().into_owned();
    if check_or_mark_redirect(&ev.session_id, &ev.tool_name, &real_str) {
        record_bypass(&ev.session_id, "retry_same_path", &ev.tool_name, target_path);
        return FsRouteOutcome::Allow;
    }
    FsRouteOutcome::Block(redirect_reason(ev, target_path, &roots, cli_mode))
}

pub fn run_fs_router(payload: &Value, session_start_flag: bool, with_pre_tap: bool, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    if ev.runtime != Runtime::Antigravity { return 0; }
    let hook_event = if session_start_flag || ev.hook_event == "SessionStart" { "SessionStart" } else if !ev.hook_event.is_empty() { ev.hook_event.as_str() } else { "PreToolUse" };
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if hook_event == "SessionStart" {
        let text = session_start_text(&ev, &cfg).unwrap_or_default();
        return adapter::emit_inject(&ev, "ek-mcp-fs-router.py", "SessionStart", &text, t0);
    }
    if with_pre_tap && adapter::is_hook_enabled(&cfg, "ek-file-metrics-tap") { metrics_tap::record_pre_tap_for(payload, &ev); }
    match evaluate_fs_router(payload, &ev, &cfg) {
        FsRouteOutcome::Allow => adapter::emit_allow(&ev, "ek-mcp-fs-router.py", hook_event, false, t0),
        FsRouteOutcome::OverwritePath(full) => {
            crate::audit::record_hook_event("ek-mcp-fs-router.py", &ev, "PreToolUse", "allow", None, t0);
            println!("{}", json!({"decision": "allow", "overwrite": {"Path": full}}));
            0
        }
        FsRouteOutcome::Block(msg) => adapter::emit_block(&ev, "ek-mcp-fs-router.py", "PreToolUse", &msg, "deny", t0),
    }
}
