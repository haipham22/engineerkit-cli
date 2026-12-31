use super::*;
use crate::cli_style::tests_support::TestEnv;
use crate::cli_style::{set_color_override, B_BLUE, RESET};

#[test]
fn fnv1a_is_stable_and_distinguishes_inputs() {
    assert_eq!(fnv1a_hex(""), "cbf29ce484222325");
    assert_eq!(fnv1a_hex("a"), "af63dc4c8601ec8c");
    assert_ne!(fnv1a_hex("a"), fnv1a_hex("b"));
    assert_eq!(fnv1a_hex("abc").len(), 16);
}

#[test]
fn write_tee_writes_once_into_tee_dir() {
    let t = TestEnv::new("out-tee");
    let p = write_tee("hello tee").expect("tee path");
    assert!(p.starts_with(t.path("tee")));
    assert_eq!(p.file_name().unwrap().to_string_lossy(), format!("{}.txt", &fnv1a_hex("hello tee")[..12]));
    assert_eq!(fs::read_to_string(&p).unwrap(), "hello tee");
    // second call reuses the same file without rewriting it
    fs::write(&p, "changed").unwrap();
    assert_eq!(write_tee("hello tee").unwrap(), p);
    assert_eq!(fs::read_to_string(&p).unwrap(), "changed");
}

#[test]
fn write_tee_falls_back_to_temp_dir_and_fails_on_bad_dir() {
    let mut t = TestEnv::new("out-tee2");
    t.set("MCP_TOOL_HUB_TEE_DIR", "");
    let p = write_tee("fallback-tee-content-for-ek-tests").expect("fallback path");
    assert!(p.starts_with(std::env::temp_dir().join("ek-mcp-tee")));
    let _ = fs::remove_file(&p);
    let blocker = t.write("blocker", "x");
    t.set("MCP_TOOL_HUB_TEE_DIR", &format!("{blocker}/sub"));
    assert!(write_tee("x").is_none(), "dir under a regular file cannot be created");
}

#[test]
fn extract_outline_lists_symbols() {
    let _t = TestEnv::new("out-outline");
    let src = "use x;\npub fn alpha() {}\n  struct Beta;\n# Heading\nlet z = 1;\nexport default function gamma() {}\npub(crate) async fn delta() {}";
    let out = extract_outline(src, "dir/file.rs");
    let mut lines = out.lines();
    assert_eq!(lines.next().unwrap(), "READ dir/file.rs  (outline, 5 symbols in 7 lines)");
    let rest: Vec<&str> = lines.collect();
    assert_eq!(rest, vec!["    2: pub fn alpha() {}", "    3:   struct Beta;", "    4: # Heading", "    6: export default function gamma() {}", "    7: pub(crate) async fn delta() {}"]);
}

#[test]
fn extract_outline_previews_when_no_symbols() {
    let _t = TestEnv::new("out-outline2");
    let src: String = (1..=40).map(|i| format!("line {i}\n")).collect();
    let out = extract_outline(&src, "plain.txt");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "READ plain.txt  (outline, 40 lines, top 30)");
    assert_eq!(lines.len(), 31);
    assert_eq!(lines[30], "   30: line 30");
}

#[test]
fn extract_outline_colored_header() {
    let _t = TestEnv::new("out-outline3");
    set_color_override(true);
    let out = extract_outline("fn a() {}", "a.rs");
    assert!(out.starts_with(&format!("{B_BLUE}📖 READ   {RESET}")));
    assert!(out.contains(" · 1 symbols in 1 lines"));
}

#[test]
fn slice_utf8_bytes_respects_char_boundaries() {
    assert_eq!(slice_utf8_bytes("abc", 10), "abc");
    assert_eq!(slice_utf8_bytes("abcdef", 3), "abc");
    assert_eq!(slice_utf8_bytes("ééé", 3), "é");
    assert_eq!(slice_utf8_bytes("é", 1), "");
}

#[test]
fn condense_output_passthrough_when_small() {
    assert_eq!(condense_output("short", 100, None), "short");
}

#[test]
fn condense_output_few_lines_truncates_bytes_with_tee() {
    let t = TestEnv::new("out-cond1");
    let raw = "x".repeat(50);
    let out = condense_output(&raw, 10, None);
    assert!(out.starts_with("xxxxxxxxxx\n... [40 bytes omitted | tee: "), "{out}");
    assert!(out.contains(&t.path("tee").to_string_lossy().into_owned()));
    // a long first line also takes the byte-truncation path even with many lines
    let raw2 = format!("{}\n{}", "y".repeat(30), "z\n".repeat(20));
    let out2 = condense_output(&raw2, 20, None);
    assert!(out2.starts_with(&format!("{}\n... [", "y".repeat(20))), "{out2}");
}

#[test]
fn condense_output_head_tail_with_omitted_symbols() {
    let t = TestEnv::new("out-cond2");
    let mut lines: Vec<String> = (1..=60).map(|i| format!("line number {i:03}")).collect();
    lines[29] = "fn hidden_symbol() {".to_string();
    let raw = lines.join("\n");
    let out = condense_output(&raw, 300, None);
    assert!(out.starts_with("line number 001\n"));
    assert!(out.ends_with("line number 060"));
    assert!(out.contains("omitted symbols:\n  L30: fn hidden_symbol() {"), "{out}");
    assert!(out.contains(" of 60 omitted ("));
    assert!(out.contains(&format!("tee: {}", t.path("tee").display())));
    // a slice keeps the line numbers of its file
    let out2 = condense_output(&raw, 300, Some((101, 500)));
    assert!(out2.contains("L130: fn hidden_symbol()") && out2.contains(" of 500 omitted (") && out2.contains("| pass -s 1"), "{out2}");
}

#[test]
fn condense_output_without_symbols_and_full_cover() {
    let _t = TestEnv::new("out-cond3");
    let raw: String = (1..=60).map(|i| format!("row {i:03}")).collect::<Vec<_>>().join("\n");
    let out = condense_output(&raw, 200, None);
    assert!(!out.contains("omitted symbols"));
    assert!(out.contains("... [output lines ") && out.contains("| narrow the path or pattern]"), "{out}");
    // head budget too small for line 1 but the tail covers every other line: nothing omitted -> raw returned
    let raw2 = format!("{}\n{}", "h".repeat(80), ["ab"; 8].join("\n"));
    assert_eq!(condense_output(&raw2, 100, None), raw2);
}

#[test]
fn select_json_path_variants() {
    let doc = r#"{"a":{"b":[{"n":"x"},{"n":"y"}],"s":"str","num":3},"arr":[10,20]}"#;
    assert_eq!(select_json_path(doc, "a.s").unwrap(), "str");
    assert_eq!(select_json_path(doc, ".a.num").unwrap(), "3");
    assert_eq!(select_json_path(doc, "a.b.1.n").unwrap(), "y");
    assert_eq!(select_json_path(doc, "a.b.*.n").unwrap(), "[\n  \"x\",\n  \"y\"\n]");
    assert_eq!(select_json_path(doc, "arr.0").unwrap(), "10");
    let whole = select_json_path(doc, "  ").unwrap();
    assert!(whole.contains("\"arr\""));
    assert_eq!(select_json_path(doc, "a.missing").unwrap_err(), "json_path 'a.missing' not found");
    assert!(select_json_path(doc, "arr.x").is_err());
    assert!(select_json_path(doc, "a.s.deeper").is_err());
    assert!(select_json_path(doc, "a.*").is_err(), "* on object is not found");
    assert!(select_json_path("{bad", "a").unwrap_err().starts_with("invalid JSON: "));
}

#[test]
fn check_cli_privacy_blocks_and_approves() {
    assert_eq!(check_cli_privacy("src/main.rs"), Ok("src/main.rs"));
    let err = check_cli_privacy(".env").unwrap_err();
    assert!(err.contains("Blocked sensitive file '.env'"));
    assert!(err.contains("APPROVED:.env"));
    assert_eq!(check_cli_privacy("APPROVED:.env"), Ok(".env"));
}

#[test]
fn record_cli_metric_appends_row() {
    let t = TestEnv::new("out-metric");
    record_cli_metric("unit_tool", 100, 40, 1.23456, false, Some(7));
    record_cli_metric("unit_tool2", 10, 40, 0.0, true, None);
    let rows: Vec<Value> = t.metrics().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["tool"], "unit_tool");
    assert_eq!(rows[0]["server"], "ek-cli");
    assert_eq!(rows[0]["exec_ms"], 1.23);
    assert_eq!(rows[0]["saved_chars"], 60);
    assert_eq!(rows[0]["input_lines"], 7);
    assert_eq!(rows[1]["saved_chars"], 0);
    assert_eq!(rows[1]["is_error"], true);
    assert!(rows[1].get("input_lines").is_none());
}

#[test]
fn check_cli_privacy_looks_at_the_file_a_link_leads_to() {
    use std::os::unix::fs::symlink;
    let t = crate::tests::TempDir::new("privacy-links");
    for name in [".env", ".ENV.local", "plain.txt", "credentials-lab/.git/HEAD", "credentials-lab/app/a.txt"] { t.write(name, "x"); }
    for (target, link) in [(".env", "app.conf"), ("app.conf", "twice"), (".ENV.local", "upper"), (".env.new", "not-there-yet"), (".env", "x.example"),
                           ("plain.txt", "fine"), ("credentials-lab/app/a.txt", "deep")] { symlink(target, t.join(link)).unwrap(); }
    for name in ["app.conf", "twice", "upper", "not-there-yet", "x.example"] {
        let path = t.join(name).to_string_lossy().into_owned();
        let err = check_cli_privacy(&path).unwrap_err();
        assert!(err.contains("leads to") && err.contains(&format!("APPROVED:{path}")), "{err}");
        assert_eq!(check_cli_privacy(&format!("APPROVED:{path}")), Ok(path.as_str()));
    }
    for name in ["fine", "deep", "missing.txt", "plain.txt"] { assert!(check_cli_privacy(&t.join(name).to_string_lossy()).is_ok(), "{name}"); }
}

#[test]
fn a_file_really_called_approved_is_opened_as_it_is_named() {
    let (t, mut env) = (crate::tests::TempDir::new("approved-name"), crate::tests::EnvGuard::new());
    for name in ["APPROVED: minutes.md", "APPROVED:prod.env"] { t.write(name, "x"); }
    env.chdir(t.path());
    assert_eq!(check_cli_privacy("APPROVED: minutes.md"), Ok("APPROVED: minutes.md"));
    assert_eq!(check_cli_privacy("APPROVED: new.md"), Ok("APPROVED: new.md"), "also when the file is not there yet");
    assert!(check_cli_privacy("APPROVED: .env").is_err());
    assert!(check_cli_privacy("APPROVED:prod.env").is_err(), "the name of the file is no approval");
    assert_eq!(check_cli_privacy("APPROVED:.env"), Ok(".env"));
}
