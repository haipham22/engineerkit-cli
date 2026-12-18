use super::*;
use crate::adapter::Runtime;

fn ev(tool: &str, raw_args: Value, cwd: &str) -> NormalizedEvent {
    NormalizedEvent {
        runtime: Runtime::Antigravity,
        hook_event: String::new(),
        session_id: String::new(),
        transcript_path: String::new(),
        cwd: PathBuf::from(cwd),
        plugin_root: PathBuf::from(cwd),
        artifact_dir: String::new(),
        invocation_num: None,
        tool_name: tool.into(),
        tool_input: json!({}),
        raw_args,
    }
}

const CWD: &str = "/ek-redirect-proj";

fn cli(tool: &str, args: Value, target: &str) -> String {
    redirect_reason(&ev(tool, args, CWD), target, &[], true)
}

fn mcp(tool: &str, args: Value, target: &str) -> String {
    redirect_reason(&ev(tool, args, CWD), target, &[PathBuf::from(CWD)], false)
}

#[test]
fn cli_read_variants() {
    let t = "/ek-redirect-proj/src/app.py";
    assert_eq!(cli("Read", json!({"StartLine": 10, "EndLine": 20}), t), "File CLI Routing: run `ek read 'src/app.py:10-20'` via `run_command`.");
    assert_eq!(cli("Read", json!({"StartLine": 10}), t), "File CLI Routing: run `ek read 'src/app.py:10-130'` via `run_command`.");
    assert_eq!(cli("Read", json!({"EndLine": 50}), t), "File CLI Routing: run `ek read 'src/app.py:1-50'` via `run_command`.");
    let none = cli("Read", json!({"StartLine": "x"}), t);
    assert!(none.starts_with("File CLI Routing: run `ek read 'src/app.py' --outline`"), "{none}");
    assert!(none.contains("`ek read 'src/app.py:-20'`"));
    let arch = cli("Read", json!({"StartLine": 1}), "/ek-redirect-proj/dist/a.tar.gz");
    assert!(arch.contains("`ek read 'dist/a.tar.gz'`") && arch.contains("--entry"), "{arch}");
    let outside = cli("Read", json!({}), "/ek-elsewhere/z.rs");
    assert!(outside.contains("'/ek-elsewhere/z.rs'"), "{outside}");
}

#[test]
fn cli_edit_variants() {
    let t = "/ek-redirect-proj/src/a.rs";
    let json_edit = cli("Edit", json!({}), "/ek-redirect-proj/Pkg.JSON");
    assert_eq!(json_edit, "File CLI Routing: run `ek patch-json 'Pkg.JSON' --set 'key=value'` via `run_command` for JSON edits.");

    let small = cli("Edit", json!({"Target": "x = 1"}), t);
    assert!(small.starts_with("File CLI Routing: run `ek edit 'src/a.rs' --old"), "{small}");

    let big: String = (1..=9).map(|i| format!("line {i}\n")).collect();
    let large = cli("Edit", json!({"Target": big}), t);
    assert_eq!(large, "File CLI Routing: large block edit (>=8 lines) — run `ek patch 'src/a.rs' --start \"line 1\" --end \"line 9\" <<'EOF' ... EOF` via `run_command`.");

    // Claude-style old_string, and MultiEdit Edits pick the longest candidate.
    let blank_heavy = "\n".repeat(10);
    let blank = cli("Edit", json!({"old_string": blank_heavy}), t);
    assert!(blank.contains("ek edit"), "only blank lines -> small edit hint");
    let long_line = format!("{}\n{}", "a".repeat(100), "b\n".repeat(8));
    let multi = cli("MultiEdit", json!({"Target": "short", "Edits": [{"Target": long_line}, {"Other": 1}]}), t);
    let want_start = format!("--start {:?}", "a".repeat(70));
    assert!(multi.contains(&want_start), "{multi}");
    assert!(multi.contains("--end \"b\""), "{multi}");
}

#[test]
fn cli_write_hint() {
    assert_eq!(cli("Write", json!({}), "/ek-redirect-proj/n.txt"), "File CLI Routing: run `ek write 'n.txt' <<'EOF' ... EOF` via `run_command`.");
}

#[test]
fn mcp_variants() {
    let t = "/ek-redirect-proj/src/a.rs";
    assert_eq!(mcp("Read", json!({}), t), r#"File MCP Pilot: use call_mcp_tool(ServerName='engineerkit_ek', ToolName='read', Arguments={"file":"src/a.rs"})."#);
    assert_eq!(mcp("Read", json!({"EndLine": 9}), t), r#"File MCP Pilot: use call_mcp_tool(ServerName='engineerkit_ek', ToolName='read', Arguments={"end_line":9,"file":"src/a.rs","start_line":1})."#);
    assert_eq!(mcp("Read", json!({"StartLine": 4}), t), r#"File MCP Pilot: use call_mcp_tool(ServerName='engineerkit_ek', ToolName='read', Arguments={"file":"src/a.rs","start_line":4})."#);
    assert!(mcp("Edit", json!({}), "/ek-redirect-proj/p.json").contains("ToolName='patch_json'"));
    let patch = mcp("MultiEdit", json!({}), t);
    assert!(patch.contains("ToolName='patch'") && patch.contains("\"start_anchor\":\"...\""), "{patch}");
    let write = mcp("Write", json!({}), t);
    assert!(write.contains("ToolName='write'") && write.contains("\"file\":\"src/a.rs\""), "{write}");
}

#[test]
fn helpers() {
    assert!(is_edit_tool("Edit") && is_edit_tool("MultiEdit") && !is_edit_tool("Write"));
    let e = ev("Read", json!({"StartLine": 3, "EndLine": "x"}), "/");
    assert_eq!(line_arg(&e, "StartLine"), Some(3));
    assert_eq!(line_arg(&e, "EndLine"), None);
}
