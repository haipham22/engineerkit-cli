use crate::audit;
use crate::notice_flush;
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Runtime { Claude, Antigravity }
impl Runtime {
    pub fn as_str(self) -> &'static str { if self == Runtime::Antigravity { "antigravity" } else { "claude" } }
}

pub struct NormalizedEvent {
    pub runtime: Runtime,
    pub hook_event: String,
    pub session_id: String,
    pub transcript_path: String,
    pub cwd: PathBuf,
    pub plugin_root: PathBuf,
    pub artifact_dir: String,
    pub invocation_num: Option<i64>,
    pub tool_name: String,
    pub tool_input: Value,
    pub raw_args: Value,
}

pub fn detect_runtime(payload: &Value) -> Runtime {
    if let Some(obj) = payload.as_object() {
        if ["hookEventName", "conversationId", "toolCall", "workspacePaths"].iter().any(|k| obj.contains_key(*k)) {
            return Runtime::Antigravity;
        }
        if obj.contains_key("session_id") || obj.contains_key("tool_name") { return Runtime::Claude; }
    }
    if env::var_os("PLUGIN_ROOT").is_some() && env::var_os("CLAUDE_PLUGIN_ROOT").is_none() { return Runtime::Antigravity; }
    Runtime::Claude
}

fn norm_agy_path(val: Option<&Value>, cwd: &Path) -> String {
    let text = val.and_then(Value::as_str).unwrap_or("");
    if !text.is_empty() && !Path::new(text).is_absolute() { return cwd.join(text).to_string_lossy().into_owned(); }
    text.to_string()
}

fn resolve_antigravity_tool(tc: Option<&Value>, cwd: &Path) -> (String, Value, Value) {
    let Some(obj) = tc.and_then(Value::as_object) else { return (String::new(), json!({}), json!({})) };
    let raw_name = obj.get("name").and_then(Value::as_str).unwrap_or("");
    let args = obj.get("args").cloned().unwrap_or_else(|| json!({}));
    match raw_name {
        "write_file" => ("Write".into(), json!({"file_path": norm_agy_path(args.get("Path"), cwd), "content": args.get("Content").and_then(Value::as_str).unwrap_or("")}), args),
        "edit_file" => {
            let fp = norm_agy_path(args.get("Path"), cwd);
            if let Some(edits) = args.get("Edits").and_then(Value::as_array) {
                let mapped: Vec<Value> = edits.iter().filter_map(Value::as_object).map(|e| {
                    json!({"old_string": e.get("Target").and_then(Value::as_str).unwrap_or(""), "new_string": e.get("Replacement").and_then(Value::as_str).unwrap_or("")})
                }).collect();
                ("MultiEdit".into(), json!({"file_path": fp, "edits": mapped}), args)
            } else {
                ("Edit".into(), json!({"file_path": fp, "old_string": args.get("Target").and_then(Value::as_str).unwrap_or(""), "new_string": args.get("Replacement").and_then(Value::as_str).unwrap_or("")}), args)
            }
        }
        "read_file" => ("Read".into(), json!({"file_path": norm_agy_path(args.get("Path"), cwd)}), args),
        "run_command" => ("Bash".into(), json!({"command": args.get("CommandLine").and_then(Value::as_str).unwrap_or("")}), args),
        other => (other.to_string(), args.clone(), args),
    }
}

fn infer_exe_plugin_root() -> Option<PathBuf> {
    let exe = env::current_exe().ok()?;
    let scripts = exe.parent()?;
    (scripts.file_name().and_then(|n| n.to_str()) == Some("scripts")).then(|| scripts.parent().map(Path::to_path_buf)).flatten()
}

pub fn normalize_event(payload: &Value) -> NormalizedEvent {
    let runtime = detect_runtime(payload);
    let obj = payload.as_object();
    let ws_first = obj.and_then(|o| o.get("workspacePaths")).and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str);
    let cwd = env::var("CLAUDE_PROJECT_DIR").ok().filter(|s| !s.is_empty())
        .or_else(|| obj.and_then(|o| o.get("cwd")).and_then(Value::as_str).map(String::from))
        .or_else(|| ws_first.map(String::from)).map(PathBuf::from)
        .or_else(|| env::current_dir().ok()).unwrap_or_else(|| PathBuf::from("."));
    let plugin_root = env::var("CLAUDE_PLUGIN_ROOT").ok().filter(|s| !s.is_empty())
        .or_else(|| env::var("PLUGIN_ROOT").ok().filter(|s| !s.is_empty())).map(PathBuf::from)
        .or_else(infer_exe_plugin_root).unwrap_or_else(|| cwd.clone());
    let (tool_name, tool_input, raw_args) = if runtime == Runtime::Antigravity {
        resolve_antigravity_tool(obj.and_then(|o| o.get("toolCall")), &cwd)
    } else {
        let tn = obj.and_then(|o| o.get("tool_name")).and_then(Value::as_str).unwrap_or("").to_string();
        let ti = obj.and_then(|o| o.get("tool_input")).cloned().unwrap_or_else(|| json!({}));
        (tn, ti.clone(), ti)
    };
    let session_id = obj.and_then(|o| o.get("session_id").or_else(|| o.get("conversationId")))
        .and_then(|v| v.as_str().map(String::from).or_else(|| v.as_i64().map(|n| n.to_string()))).unwrap_or_default();
    let transcript_path = obj.and_then(|o| o.get("transcript_path").or_else(|| o.get("transcriptPath"))).and_then(Value::as_str).unwrap_or("").to_string();
    let hook_event = obj.and_then(|o| o.get("hookEventName")).and_then(Value::as_str).unwrap_or("").to_string();
    let artifact_dir = obj.and_then(|o| o.get("artifactDirectoryPath")).and_then(Value::as_str).unwrap_or("").to_string();
    let invocation_num = obj.and_then(|o| o.get("invocationNum")).and_then(Value::as_i64);
    NormalizedEvent { runtime, hook_event, session_id, transcript_path, cwd, plugin_root, artifact_dir, invocation_num, tool_name, tool_input, raw_args }
}

fn merge_json(target: &mut Value, source: Value) {
    if let (Some(t_obj), Value::Object(s_obj)) = (target.as_object_mut(), source) {
        for (k, v) in s_obj {
            if v.as_object().is_some_and(|o| !o.is_empty()) {
                let entry = t_obj.entry(k).or_insert_with(|| json!({}));
                if !entry.is_object() { *entry = json!({}); }
                merge_json(entry, v);
            } else { t_obj.insert(k, v); }
        }
    }
}

pub fn load_config(cwd: &Path, runtime: Runtime) -> Value {
    let mut merged = json!({"hooks": {"dev-rules-reminder": true, "context-tracking": true, "scout-block": true, "post-edit-simplify-reminder": true, "privacy-block": true}});
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(env::temp_dir);
    let globals: Vec<PathBuf> = if let Ok(explicit) = env::var("EK_CONFIG_GLOBAL") {
        if !explicit.is_empty() { vec![PathBuf::from(explicit)] } else { vec![] }
    } else if runtime == Runtime::Antigravity { vec![home.join(".claude/.ek.json"), home.join(".gemini/.ek.json")] }
    else { vec![home.join(".gemini/.ek.json"), home.join(".claude/.ek.json")] };
    let local = env::var("EK_CONFIG_LOCAL").ok().filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| cwd.join(".ek.json"));
    for path in globals.into_iter().chain(std::iter::once(local)) {
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(parsed) = serde_json::from_str::<Value>(&raw) { merge_json(&mut merged, parsed); }
        }
    }
    merged
}

pub fn is_hook_enabled(cfg: &Value, hook_name: &str) -> bool {
    cfg.get("hooks").and_then(|h| h.get(hook_name)).and_then(Value::as_bool) != Some(false)
}

pub fn emit_allow(ev: &NormalizedEvent, hook_name: &str, hook_event: &str, passive: bool, t0: Instant) -> i32 {
    if !passive { audit::record_hook_event(hook_name, ev, hook_event, "allow", None, t0); }
    if ev.runtime == Runtime::Antigravity {
        println!("{}", if hook_event == "PreToolUse" { r#"{"decision": "allow"}"# } else { "{}" });
    } else if hook_event == "PostToolUse" { println!(r#"{{"continue": true}}"#); }
    0
}

pub fn emit_allow_ctx(ev: &NormalizedEvent, hook_name: &str, hook_event: &str, ctx: Option<&str>, t0: Instant) -> i32 {
    let Some(msg) = ctx.filter(|s| !s.is_empty()) else { return emit_allow(ev, hook_name, hook_event, false, t0) };
    audit::record_hook_event(hook_name, ev, hook_event, "allow", None, t0);
    if ev.runtime == Runtime::Antigravity {
        let _ = notice_flush::queue_notice(ev, msg);
        println!("{}", if hook_event == "PreToolUse" { r#"{"decision": "allow"}"# } else { "{}" });
    } else if hook_event == "PostToolUse" {
        println!("{}", json!({"continue": true, "additionalContext": msg}));
    } else {
        println!("{}", json!({"hookSpecificOutput": {"hookEventName": hook_event, "permissionDecision": "allow", "additionalContext": msg}}));
    }
    0
}

pub fn emit_block(ev: &NormalizedEvent, hook_name: &str, hook_event: &str, reason: &str, decision: &str, t0: Instant) -> i32 {
    audit::record_hook_event(hook_name, ev, hook_event, decision, Some(reason), t0);
    if ev.runtime == Runtime::Antigravity {
        println!("{}", json!({"decision": decision, "reason": reason.trim()}));
        return 0;
    }
    let _ = io::stderr().write_all(reason.as_bytes());
    if !reason.ends_with('\n') { let _ = io::stderr().write_all(b"\n"); }
    2
}

pub fn emit_inject(ev: &NormalizedEvent, hook_name: &str, hook_event: &str, text: &str, t0: Instant) -> i32 {
    audit::record_hook_event(hook_name, ev, hook_event, if text.is_empty() { "noop" } else { "inject" }, None, t0);
    if text.is_empty() { if ev.runtime == Runtime::Antigravity { println!("{{}}"); } return 0; }
    if ev.runtime == Runtime::Antigravity { println!("{}", json!({"injectSteps": [{"systemMessage": {"systemMessage": text}}]})); }
    else { println!("{text}"); }
    0
}

#[cfg(test)]
mod tests;
