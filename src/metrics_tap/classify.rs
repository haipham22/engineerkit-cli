use serde_json::{Map, Value};

const HUB_SERVERS: &[&str] = &["engineerkit_ek", "ek", "engineerkit_mcp-tool-hub", "mcp-tool-hub"];

fn flat_fs_canonical(tool: &str) -> Option<&'static str> {
    match tool {
        "read" => Some("read_text_file"), "ls" => Some("list_directory"), "grep" => Some("grep_files"),
        "patch" => Some("patch_anchor"), "patch_json" => Some("patch_json"), "replace" => Some("replace_in_files"),
        "edit" => Some("edit_file"), "write" => Some("write_file"), "rm" | "delete" => Some("delete_file"), _ => None,
    }
}

type CallClass = (&'static str, String, usize, Option<String>);
type Args<'a> = Option<&'a Map<String, Value>>;

fn arg_str<'a>(args: Args<'a>, key: &str) -> &'a str {
    args.and_then(|a| a.get(key)).and_then(Value::as_str).unwrap_or("")
}

/// Flat ek / hub fs tool call (`ServerName` in HUB_SERVERS with a known fs tool).
fn classify_hub_fs(srv_name: &str, tool_name: &str, hub_args: Args) -> Option<CallClass> {
    if !HUB_SERVERS.contains(&srv_name) {
        return None;
    }
    let mapped = flat_fs_canonical(tool_name)?;
    let flist = hub_args.and_then(|h| h.get("files").or_else(|| h.get("dirs")).or_else(|| h.get("paths"))).and_then(Value::as_array);
    let count = flist.map(Vec::len).filter(|&n| n > 0).unwrap_or(1);
    let canon = if tool_name == "read" && hub_args.and_then(|h| h.get("files")).is_some_and(Value::is_array) {
        "read_multiple_files"
    } else {
        mapped
    };
    Some(("agy-hub-fs", canon.to_string(), count, None))
}

fn classify_mcp_call(raw_name: &str, args: Args) -> CallClass {
    let srv_name = arg_str(args, "ServerName");
    let tool_name = arg_str(args, "ToolName");
    let hub_args = args.and_then(|a| a.get("Arguments")).and_then(Value::as_object);
    if let Some(hub_fs) = classify_hub_fs(srv_name, tool_name, hub_args) {
        return hub_fs;
    }
    let fallback_tool = if tool_name.is_empty() { raw_name } else { tool_name };
    let non_empty = |key: &str| hub_args.and_then(|h| h.get(key)).and_then(Value::as_str).filter(|s| !s.is_empty());
    let server = non_empty("server").unwrap_or(srv_name);
    let tool = non_empty("tool").unwrap_or(fallback_tool);
    let inner = hub_args.and_then(|h| h.get("arguments")).and_then(Value::as_object).or(hub_args);
    let count = inner.and_then(|i| i.get("paths")).and_then(Value::as_array).map(Vec::len).filter(|&n| n > 0).unwrap_or(1);
    let channel = if server == "filesystem" { "agy-hub-fs" } else { "agy-mcp-other" };
    (channel, tool.to_string(), count, None)
}

pub(super) fn classify_call(tool_call: Option<&Value>) -> CallClass {
    let tc = tool_call.and_then(Value::as_object);
    let raw_name = tc.and_then(|t| t.get("name")).and_then(Value::as_str).unwrap_or("");
    let args = tc.and_then(|t| t.get("args")).and_then(Value::as_object);
    match raw_name {
        "read_file" | "write_file" | "edit_file" => ("agy-native", raw_name.to_string(), 1, None),
        "run_command" => ("agy-cmd", "run_command".to_string(), 1, Some(arg_str(args, "CommandLine").to_string())),
        "call_mcp_tool" => classify_mcp_call(raw_name, args),
        _ => ("other", raw_name.to_string(), 1, None),
    }
}

#[cfg(test)]
mod tests;
