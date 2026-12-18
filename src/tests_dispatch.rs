//! Dispatch tests for run(): it reads env::args, so it is exercised by spawning the
//! built ek binary (target/<profile>/ek, next to this test harness's deps/ dir).
//! Child processes get an explicit hermetic env; the parent's env is never mutated.
use crate::tests::{unique, TempDir};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

fn ek_bin() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let bin = exe.parent()?.parent()?.join(format!("ek{}", std::env::consts::EXE_SUFFIX));
    bin.is_file().then_some(bin)
}

fn run_ek(bin: &Path, td: &TempDir, metrics: &str, args: &[&str], stdin: &str, plugin_root: Option<&Path>) -> Output {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .current_dir(td.path())
        .env("HOME", td.join("home"))
        .env("TMPDIR", td.join("tmp"))
        .env("EK_FILE_METRICS_DIR", td.join(metrics))
        .env("EK_CONFIG_GLOBAL", "/nonexistent/ek-unit-test.json")
        .env("CLAUDE_PROJECT_DIR", td.path())
        .env("EK_NO_TELEMETRY", "1")
        .env_remove("USERPROFILE")
        .env_remove("EK_CONFIG_LOCAL")
        .env_remove("PLUGIN_ROOT")
        .env_remove("SENTRY_DSN")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    match plugin_root {
        Some(p) => cmd.env("CLAUDE_PLUGIN_ROOT", p),
        None => cmd.env_remove("CLAUDE_PLUGIN_ROOT"),
    };
    let mut child = cmd.spawn().expect("spawn ek");
    child.stdin.take().expect("stdin").write_all(stdin.as_bytes()).expect("write stdin");
    child.wait_with_output().expect("wait ek")
}

fn recorded_hooks(td: &TempDir, metrics: &str) -> Vec<String> {
    fs::read_to_string(td.join(metrics).join("hook-events.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|r| r["hook"].as_str().map(String::from))
        .collect()
}

fn fixture(tag: &str) -> TempDir {
    let td = TempDir::new(tag);
    td.mkdir("home");
    td.mkdir("tmp");
    td.write("a.txt", "hi\n");
    td
}

#[test]
fn hooks_subcommand_routes_each_name_to_its_handler() {
    let Some(bin) = ek_bin() else {
        eprintln!("skipped: ek binary not built");
        return;
    };
    let td = fixture("dispatch");
    let payload = json!({
        "session_id": unique("dispatch"),
        "cwd": td.path().to_string_lossy(),
        "transcript_path": "/dev/null",
        "tool_name": "Read",
        "tool_input": {"file_path": td.join("a.txt").to_string_lossy()}
    })
    .to_string();
    // (hook name, audit rows it records for a harmless Read)
    let table: &[(&str, &[&str])] = &[
        ("mcp-privacy-guard", &["mcp_file_privacy_guard.py"]),
        ("privacy-block", &["privacy_block.py"]),
        ("scout-block", &["scout_block.py"]),
        ("pre-guard", &["privacy_block.py"]),
        ("mcp-fs-router", &[]),
        ("pre-pilot", &[]),
        ("metrics-tap", &[]),
        ("metrics-tap-post", &[]),
        ("pre-mcp", &["mcp_file_privacy_guard.py"]),
        ("notice-flush", &[]),
        ("descriptive-name", &["descriptive_name.py"]),
        ("prototype-guard", &["ek_prototype_guard.py"]),
        ("demo-leak-guard", &["ek_demo_leak_guard.py"]),
        ("write-integrity-guard", &["ek_write_integrity_guard.py"]),
        ("pre-write", &["pre-write"]),
        ("post-edit-simplify-reminder", &["post_edit_simplify_reminder.py"]),
        ("factory-router", &["ek_factory_router.py"]),
        ("dev-rules-reminder", &["dev_rules_reminder.py"]),
        ("check-update", &[]),
    ];
    for (i, (name, expected)) in table.iter().enumerate() {
        let metrics = format!("m{i}");
        let out = run_ek(&bin, &td, &metrics, &["hooks", name], &payload, None);
        assert_eq!(out.status.code(), Some(0), "{name}: {}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(recorded_hooks(&td, &metrics), *expected, "{name}");
    }
}

#[test]
fn unknown_hook_is_delegated_to_python_script() {
    let Some(bin) = ek_bin() else {
        eprintln!("skipped: ek binary not built");
        return;
    };
    let td = fixture("dispatch-delegate");
    let plugin = td.mkdir("plugin");
    td.write(
        "plugin/hooks/custom_probe.py",
        "import sys\nopen(sys.argv[1], 'w').write(sys.stdin.read() + '|' + sys.argv[2])\nsys.exit(5)\n",
    );
    let marker = td.join("marker.txt");
    let out = run_ek(&bin, &td, "m", &["hooks", "custom-probe", &marker.to_string_lossy(), "extra"], "{\"k\": 1}", Some(&plugin));
    assert_eq!(out.status.code(), Some(5), "python exit code propagated");
    assert_eq!(fs::read_to_string(&marker).unwrap(), "{\"k\": 1}|extra");
}

#[test]
fn check_update_cli_and_unknown_subcommand() {
    let Some(bin) = ek_bin() else {
        eprintln!("skipped: ek binary not built");
        return;
    };
    let td = fixture("dispatch-misc");
    let out = run_ek(&bin, &td, "m", &["check-update"], "", None);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "version metadata unreadable\n", "remote lookup disabled");
    let out = run_ek(&bin, &td, "m", &["check-update", "--hook"], "{}", None);
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), "", "hook mode stays silent");
    let out = run_ek(&bin, &td, "m", &["no-such-subcommand"], "", None);
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty(), "unknown subcommands are a silent no-op");
}
