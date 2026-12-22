use crate::adapter::{self, NormalizedEvent, Runtime};
use crate::audit;
use crate::grep_scope_hook;
use crate::dev_rules;
use crate::fs_router::{self, FsRouteOutcome};
use crate::metrics_tap;
use crate::notice_flush;
use crate::post_and_session;
use crate::privacy;
use crate::scout_block;
use crate::user_diff;
use crate::write_guards;
use serde_json::{json, Value};
use std::time::Instant;

fn is_claude_mcp_file_tool(tool_name: &str) -> bool {
    tool_name == "call_tool"
        || tool_name.starts_with("mcp__filesystem__")
        || tool_name.starts_with("mcp__ek__")
        || tool_name.starts_with("mcp__mcp-tool-hub__")
        || tool_name.starts_with("mcp__plugin_engineerkit_ek__")
        || tool_name.starts_with("mcp__plugin_engineerkit_mcp-tool-hub__")
}

pub fn run_session_start(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    if ev.runtime != Runtime::Antigravity {
        return post_and_session::run_check_update(payload, true, t0);
    }
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    let mut parts = Vec::new();
    if let Some(upd) = post_and_session::check_update_notice(&ev) {
        parts.push(upd);
    }
    if let Some(cheat) = fs_router::session_start_text(&ev, &cfg) {
        parts.push(cheat);
    }
    adapter::emit_inject(&ev, "session-start", "SessionStart", &parts.join("\n\n"), t0)
}

pub fn run_user_prompt(payload: &Value, t0: Instant) -> i32 {
    dev_rules::run_pre_invocation(payload, t0)
}

fn agy_mcp_privacy(ev: &NormalizedEvent, cfg: &Value, t0: Instant) -> i32 {
    if let Some(path) = privacy::check_mcp_privacy_violation(ev, cfg) {
        let reason = format!("Sensitive MCP file access requires user approval: {path}");
        return adapter::emit_block(ev, "mcp_file_privacy_guard.py", "PreToolUse", &reason, "ask", t0);
    }
    adapter::emit_allow(ev, "pre-tool", "PreToolUse", true, t0)
}

fn agy_guard_block(ev: &NormalizedEvent, cfg: &Value, t0: Instant) -> Option<i32> {
    if let Some(msg) = scout_block::evaluate_scout_block(ev, cfg) {
        return Some(adapter::emit_block(ev, "scout_block.py", "PreToolUse", &msg, "deny", t0));
    }
    let (path, _) = privacy::evaluate_privacy_block(ev, cfg)?;
    let reason = format!("Sensitive file access requires user approval: {path} (may contain API keys, passwords, or tokens).");
    Some(adapter::emit_block(ev, "privacy_block.py", "PreToolUse", &reason, "ask", t0))
}

fn agy_route(payload: &Value, ev: &NormalizedEvent, cfg: &Value, write_notices: &[String], t0: Instant) -> i32 {
    match fs_router::evaluate_fs_router(payload, ev, cfg) {
        FsRouteOutcome::Block(msg) => adapter::emit_block(ev, "ek-mcp-fs-router.py", "PreToolUse", &msg, "deny", t0),
        FsRouteOutcome::OverwritePath(full) => {
            if !write_notices.is_empty() {
                let _ = notice_flush::queue_notice(ev, &write_notices.join("\n\n"));
            }
            audit::record_hook_event("pre-tool", ev, "PreToolUse", "allow", None, t0);
            println!("{}", json!({"decision": "allow", "overwrite": {"Path": full}}));
            0
        }
        FsRouteOutcome::Allow => {
            let joined = (!write_notices.is_empty()).then(|| write_notices.join("\n\n"));
            adapter::emit_allow_ctx(ev, "pre-tool", "PreToolUse", joined.as_deref(), t0)
        }
    }
}

fn run_pre_tool_agy(payload: &Value, ev: &NormalizedEvent, cfg: &Value, t0: Instant) -> i32 {
    let raw_tc = payload.get("toolCall").and_then(|t| t.get("name")).and_then(Value::as_str).unwrap_or("");
    let is_mcp = raw_tc == "call_mcp_tool" || raw_tc.starts_with("mcp_");
    let is_native_or_cmd = matches!(raw_tc, "read_file" | "write_file" | "edit_file" | "run_command");
    if (is_mcp || is_native_or_cmd) && adapter::is_hook_enabled(cfg, "ek-file-metrics-tap") {
        metrics_tap::record_pre_tap_for(payload, ev);
    }
    if is_mcp { return agy_mcp_privacy(ev, cfg, t0); }
    if !is_native_or_cmd { return adapter::emit_allow(ev, "pre-tool", "PreToolUse", true, t0); }
    if let Some(code) = agy_guard_block(ev, cfg, t0) { return code; }
    let mut write_notices = Vec::new();
    if matches!(ev.tool_name.as_str(), "Write" | "Edit" | "MultiEdit") {
        match write_guards::evaluate_pre_write(ev, cfg) {
            Ok(ctxs) => write_notices = ctxs,
            Err((hook, msg)) => return adapter::emit_block(ev, hook, "PreToolUse", &msg, "deny", t0),
        }
    }
    agy_route(payload, ev, cfg, &write_notices, t0)
}

fn claude_guard_block(payload: &Value, ev: &NormalizedEvent, cfg: &Value, t0: Instant) -> Option<i32> {
    let guarded = matches!(ev.tool_name.as_str(), "Bash" | "Glob" | "Grep" | "Read" | "Edit" | "Write")
        && payload.get("tool_input").is_some_and(Value::is_object);
    if !guarded { return None; }
    if let Some(msg) = scout_block::evaluate_scout_block(ev, cfg) {
        return Some(adapter::emit_block(ev, "scout_block.py", "PreToolUse", &msg, "deny", t0));
    }
    let (path, _) = privacy::evaluate_privacy_block(ev, cfg)?;
    Some(adapter::emit_block(ev, "privacy_block.py", "PreToolUse", &privacy::format_claude_block_message(&path), "deny", t0))
}

fn run_pre_tool_claude(payload: &Value, ev: &NormalizedEvent, cfg: &Value, t0: Instant) -> i32 {
    if payload.is_null() {
        if adapter::is_hook_enabled(cfg, "scout-block") {
            return adapter::emit_block(ev, "scout_block.py", "PreToolUse", "ERROR: Empty input", "deny", t0);
        }
        return 0;
    }
    if ev.tool_name == "ExitPlanMode" {
        return post_and_session::run_factory_router(payload, t0);
    }
    if is_claude_mcp_file_tool(&ev.tool_name) {
        return privacy::run_mcp_privacy_guard(payload, t0);
    }
    if let Some(code) = claude_guard_block(payload, ev, cfg, t0) {
        return code;
    }
    if matches!(ev.tool_name.as_str(), "Write" | "Edit" | "MultiEdit") {
        return match write_guards::evaluate_pre_write(ev, cfg) {
            Ok(ctxs) => {
                let joined = (!ctxs.is_empty()).then(|| ctxs.join("\n\n"));
                adapter::emit_allow_ctx(ev, "pre-tool", "PreToolUse", joined.as_deref(), t0)
            }
            Err((hook, msg)) => adapter::emit_block(ev, hook, "PreToolUse", &msg, "deny", t0),
        };
    }
    audit::record_hook_event("pre-tool", ev, "PreToolUse", "allow", None, t0);
    0
}

pub fn run_pre_tool(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if ev.runtime == Runtime::Antigravity {
        return run_pre_tool_agy(payload, &ev, &cfg, t0);
    }
    run_pre_tool_claude(payload, &ev, &cfg, t0)
}

pub fn run_post_tool(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if ev.runtime == Runtime::Antigravity {
        metrics_tap::record_post_tap_for(payload, &ev, &cfg);
        if let Some(msg) = post_and_session::evaluate_post_edit_reminder(&ev, &cfg) {
            let _ = notice_flush::queue_notice(&ev, &msg);
        }
        return adapter::emit_allow(&ev, "post-tool", "PostToolUse", true, t0);
    }
    let ctx = if matches!(ev.tool_name.as_str(), "Edit" | "Write" | "MultiEdit") {
        post_and_session::evaluate_post_edit_reminder(&ev, &cfg)
    } else {
        grep_scope_hook::annotate_grep(payload, &ev, &cfg)
    };
    let sys_msg = if matches!(ev.tool_name.as_str(), "Bash" | "Edit" | "Write" | "MultiEdit") {
        user_diff::flush_user_diffs(&ev, &cfg)
    } else {
        None
    };
    if ctx.is_some() || sys_msg.is_some() {
        audit::record_hook_event("post-tool", &ev, "PostToolUse", "allow", None, t0);
        let mut out = serde_json::Map::new();
        out.insert("continue".into(), json!(true));
        if let Some(c) = ctx { out.insert("additionalContext".into(), json!(c)); }
        if let Some(m) = sys_msg { out.insert("systemMessage".into(), json!(m)); }
        println!("{}", Value::Object(out));
        return 0;
    }
    if matches!(ev.tool_name.as_str(), "Edit" | "Write" | "MultiEdit") {
        return adapter::emit_allow(&ev, "post_edit_simplify_reminder.py", "PostToolUse", false, t0);
    }
    0
}

pub fn run_post_invocation(payload: &Value, t0: Instant) -> i32 {
    let ev = adapter::normalize_event(payload);
    if ev.runtime != Runtime::Antigravity { return 0; }
    let cfg = adapter::load_config(&ev.cwd, ev.runtime);
    if let Some(md) = user_diff::flush_user_diffs(&ev, &cfg) {
        audit::record_hook_event("post-invocation", &ev, "PostInvocation", "inject", None, t0);
        println!("{}", json!({"injectSteps": [user_diff::user_markdown_step(&md)]}));
    } else {
        audit::record_hook_event("post-invocation", &ev, "PostInvocation", "noop", None, t0);
        println!("{{}}");
    }
    0
}

#[cfg(test)]
mod tests;
