use super::*;
use serde_json::json;

#[test]
fn classify_call_native_command_and_other() {
    assert_eq!(classify_call(None), ("other", String::new(), 1, None));
    let rc = json!({"name": "run_command", "args": {"CommandLine": "ls -la"}});
    assert_eq!(classify_call(Some(&rc)), ("agy-cmd", "run_command".into(), 1, Some("ls -la".into())));
    let rf = json!({"name": "edit_file"});
    assert_eq!(classify_call(Some(&rf)), ("agy-native", "edit_file".into(), 1, None));
    let x = json!({"name": "browser"});
    assert_eq!(classify_call(Some(&x)).0, "other");
}

#[test]
fn classify_call_hub_fs_tools() {
    let mk = |srv: &str, tool: &str, args: Value| json!({"name": "call_mcp_tool", "args": {"ServerName": srv, "ToolName": tool, "Arguments": args}});
    assert_eq!(classify_call(Some(&mk("ek", "read", json!({"files": ["a", "b", "c"]})))), ("agy-hub-fs", "read_multiple_files".into(), 3, None));
    assert_eq!(classify_call(Some(&mk("engineerkit_ek", "read", json!({"file": "a"})))), ("agy-hub-fs", "read_text_file".into(), 1, None));
    assert_eq!(classify_call(Some(&mk("mcp-tool-hub", "ls", json!({"dirs": []})))), ("agy-hub-fs", "list_directory".into(), 1, None));
    assert_eq!(classify_call(Some(&mk("ek", "rm", json!({"paths": ["x", "y"]})))), ("agy-hub-fs", "delete_file".into(), 2, None));
    for (t, c) in [("grep", "grep_files"), ("patch", "patch_anchor"), ("patch_json", "patch_json"), ("replace", "replace_in_files"), ("edit", "edit_file"), ("write", "write_file"), ("delete", "delete_file")] {
        assert_eq!(classify_call(Some(&mk("ek", t, json!({})))).1, c);
    }
}

#[test]
fn classify_call_generic_mcp() {
    let mk = |srv: &str, tool: &str, args: Value| json!({"name": "call_mcp_tool", "args": {"ServerName": srv, "ToolName": tool, "Arguments": args}});
    // unknown ek tool falls through to generic classification
    assert_eq!(classify_call(Some(&mk("ek", "stats", json!({})))), ("agy-mcp-other", "stats".into(), 1, None));
    let hub = mk("mcp-tool-hub", "call_tool", json!({"server": "filesystem", "tool": "read_multiple_files", "arguments": {"paths": ["a", "b"]}}));
    assert_eq!(classify_call(Some(&hub)), ("agy-hub-fs", "read_multiple_files".into(), 2, None));
    let direct = mk("filesystem", "read_text_file", json!({"paths": ["a"]}));
    assert_eq!(classify_call(Some(&direct)), ("agy-hub-fs", "read_text_file".into(), 1, None));
    let bare = json!({"name": "call_mcp_tool"});
    assert_eq!(classify_call(Some(&bare)), ("agy-mcp-other", "call_mcp_tool".into(), 1, None));
    let empty_server = mk("github", "list", json!({"server": "", "tool": ""}));
    assert_eq!(classify_call(Some(&empty_server)), ("agy-mcp-other", "list".into(), 1, None));
}
