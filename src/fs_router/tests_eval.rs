use super::tests::{cli_cfg, lock, mcp_cfg, Fixture};
use super::*;
use std::env;
use std::fs;

fn outcome(o: FsRouteOutcome) -> (&'static str, String) {
    match o {
        FsRouteOutcome::Allow => ("allow", String::new()),
        FsRouteOutcome::OverwritePath(p) => ("overwrite", p),
        FsRouteOutcome::Block(m) => ("block", m),
    }
}

fn bypass_kinds(fx: &Fixture) -> Vec<String> {
    fx.jsonl("bypass-events.jsonl").iter().map(|r| r["reason"].as_str().unwrap().to_string()).collect()
}

#[test]
fn router_allows_when_disabled_or_not_ready() {
    let _l = lock();
    let fx = Fixture::new("eval-off");
    let ev = fx.ev("Read", json!({"file_path": fx.a_rs()}), json!({}));
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &ev, &cli_cfg())).0, "allow", "not pilot-ready");
    fx.ready();
    let off = json!({"hooks": {"ek-mcp-fs-router": false}});
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &ev, &off)).0, "allow");
}

#[test]
fn file_tool_block_then_retry_allows() {
    let _l = lock();
    let fx = Fixture::new("eval-file");
    fx.ready();
    let ev = fx.ev("Read", json!({"file_path": fx.a_rs()}), json!({"StartLine": 2}));
    let (kind, msg) = outcome(evaluate_fs_router(&json!({}), &ev, &cli_cfg()));
    assert_eq!(kind, "block");
    assert_eq!(msg, "File CLI Routing: run `ek read 'src/a.rs:2-122'` via `run_command`.");
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &ev, &cli_cfg())).0, "allow", "retry of same path");
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &ev, &cli_cfg())).0, "block", "retry marker consumed");

    // Exempt target (outside roots) never blocks.
    let out = fx.ev("Read", json!({"file_path": "/ek-outside/a.rs"}), json!({}));
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &out, &cli_cfg())).0, "allow");

    // User prompt keyword bypasses.
    let w = fx.ev("Write", json!({"file_path": fx.a_rs()}), json!({}));
    let p = json!({"lastUserInput": "please use NATIVE TOOL here"});
    assert_eq!(outcome(evaluate_fs_router(&p, &w, &cli_cfg())).0, "allow");
    assert_eq!(bypass_kinds(&fx), ["retry_same_path", "user_prompt"]);
}

#[test]
fn mcp_mode_error_lease_from_transcript() {
    let _l = lock();
    let fx = Fixture::new("eval-lease");
    fx.ready();
    let mut ev = fx.ev("Edit", json!({"file_path": fx.a_rs()}), json!({}));
    let (kind, msg) = outcome(evaluate_fs_router(&json!({}), &ev, &mcp_cfg()));
    assert_eq!(kind, "block");
    assert!(msg.contains("ToolName='patch'"), "{msg}");

    let transcript = fx.tmp.path().join("t.jsonl");
    fs::write(&transcript, "line\nerror: filesystem: child exited\n").unwrap();
    ev.transcript_path = transcript.to_string_lossy().into_owned();
    ev.tool_input = json!({"file_path": fx.root.join("src/b.rs").to_string_lossy()});
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &ev, &mcp_cfg())).0, "allow");
    assert!(fx.tmp.path().join("metrics/ek-mcp-fs-error-lease.json").exists());
    assert_eq!(bypass_kinds(&fx), ["error_lease"]);

    // Lease is ignored in CLI mode.
    ev.tool_input = json!({"file_path": fx.root.join("src/c.rs").to_string_lossy()});
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &ev, &cli_cfg())).0, "block");
}

#[test]
fn bash_reads_are_routed() {
    let _l = lock();
    let fx = Fixture::new("eval-bash");
    fx.ready();
    let ev = fx.ev("Bash", json!({"command": "cat src/a.rs"}), json!({}));
    let (kind, msg) = outcome(evaluate_fs_router(&json!({}), &ev, &cli_cfg()));
    assert_eq!(kind, "block");
    assert!(msg.contains("ek read"), "{msg}");
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &ev, &cli_cfg())).0, "allow");
    assert_eq!(outcome(evaluate_fs_router(&json!({"lastUserInput": "no mcp"}), &ev, &cli_cfg())).0, "allow");
    let echo = fx.ev("Bash", json!({"command": "echo hi"}), json!({}));
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &echo, &cli_cfg())).0, "allow");
    let no_cmd = fx.ev("Bash", json!({}), json!({}));
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &no_cmd, &cli_cfg())).0, "allow");

    // Error lease file (fresh) bypasses in MCP mode.
    fs::create_dir_all(fx.tmp.path().join("metrics")).unwrap();
    fs::write(fx.tmp.path().join("metrics/ek-mcp-fs-error-lease.json"), json!({"ts": crate::audit::now_sec_ms()}).to_string()).unwrap();
    let other = fx.ev("Bash", json!({"command": "cat src/a.rs"}), json!({}));
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &other, &mcp_cfg())).0, "allow");
    assert_eq!(bypass_kinds(&fx), ["retry_same_path", "user_prompt", "error_lease"]);
}

#[test]
fn native_prefix_one_shot_escape() {
    let _l = lock();
    let fx = Fixture::new("eval-native");
    fx.ready();
    let rel = fx.ev("Read", json!({"file_path": fx.a_rs()}), json!({"Path": "/__native__ src/a.rs"}));
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &rel, &cli_cfg())), ("overwrite", fx.a_rs()));
    let (kind, msg) = outcome(evaluate_fs_router(&json!({}), &rel, &cli_cfg()));
    assert_eq!(kind, "block");
    assert!(msg.starts_with("File Routing: /__native__ 1-shot escape exhausted"), "{msg}");
    assert!(msg.contains("ek read 'src/a.rs'"), "{msg}");
    // A user-prompt bypass still overwrites after the quota is spent.
    let p = json!({"lastUserInput": "bypass mcp"});
    assert_eq!(outcome(evaluate_fs_router(&p, &rel, &cli_cfg())).0, "overwrite");

    // Exempt absolute target: overwrite without recording a bypass.
    let abs = fx.ev("Read", json!({}), json!({"Path": "native:/ek-outside/x.rs"}));
    assert_eq!(outcome(evaluate_fs_router(&json!({}), &abs, &cli_cfg())), ("overwrite", "/ek-outside/x.rs".to_string()));
    assert_eq!(bypass_kinds(&fx), ["native_prefix", "native_prefix"]);
}

fn agy_payload(fx: &Fixture, extra: Value) -> Value {
    let mut p = json!({"conversationId": fx.sid, "toolCall": {"name": "read_file", "args": {"Path": "src/a.rs"}}});
    for (k, v) in extra.as_object().unwrap() { p[k] = v.clone(); }
    p
}

fn decisions(fx: &Fixture) -> Vec<String> {
    fx.jsonl("hook-events.jsonl").iter().map(|r| format!("{}:{}", r["event"].as_str().unwrap(), r["decision"].as_str().unwrap())).collect()
}

#[test]
fn run_fs_router_end_to_end() {
    let _l = lock();
    let fx = Fixture::new("eval-run");
    let t0 = std::time::Instant::now();
    assert_eq!(run_fs_router(&json!({"session_id": "x", "tool_name": "Read"}), false, false, t0), 0, "claude runtime is a no-op");
    assert!(decisions(&fx).is_empty());

    assert_eq!(run_fs_router(&agy_payload(&fx, json!({})), true, false, t0), 0);
    assert!(session_is_pilot_ready(&fx.sid), "session start marks pilot ready");
    assert_eq!(run_fs_router(&agy_payload(&fx, json!({})), false, false, t0), 0);
    assert_eq!(run_fs_router(&agy_payload(&fx, json!({"hookEventName": "PreToolUse"})), false, false, t0), 0);
    let native = json!({"toolCall": {"name": "read_file", "args": {"Path": "/__native__/ek-outside/x"}}});
    assert_eq!(run_fs_router(&agy_payload(&fx, native), false, false, t0), 0);

    // Pre-tap writes a pending metrics file keyed by session/call id.
    let tap = json!({"toolCall": {"id": "call1", "name": "read_file", "args": {"Path": "/ek-outside/y"}}});
    assert_eq!(run_fs_router(&agy_payload(&fx, tap), false, true, t0), 0);
    let pending = env::temp_dir().join(format!("ek-ftap-{}-call1.json", fx.sid));
    assert!(pending.exists());
    let _ = fs::remove_file(&pending);

    // SessionStart from hookEventName with routing disabled injects nothing.
    fs::write(fx.tmp.path().join("ek.json"), r#"{"hooks": {"ek-mcp-fs-router": false}}"#).unwrap();
    assert_eq!(run_fs_router(&agy_payload(&fx, json!({"hookEventName": "SessionStart"})), false, false, t0), 0);

    assert_eq!(decisions(&fx), [
        "SessionStart:inject", "PreToolUse:deny", "PreToolUse:allow", "PreToolUse:allow", "PreToolUse:allow", "SessionStart:noop",
    ]);
}
