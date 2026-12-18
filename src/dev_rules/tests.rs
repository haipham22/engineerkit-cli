use super::*;
use crate::tests::{unique, EnvGuard, TempDir};

/// Removes the per-session state file that reserve_and_mark_scope writes to temp_dir.
struct SessionFile(PathBuf);
impl SessionFile {
    fn new(sid: &str) -> Self {
        Self(session_state_path(sid))
    }
    fn json(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(&self.0).expect("state file")).expect("state json")
    }
}
impl Drop for SessionFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn now_ms() -> f64 {
    (audit::now_sec_ms() * 1000.0).round()
}

#[test]
fn abspath_normalizes_dot_segments() {
    assert_eq!(abspath(Path::new("/a/./b/../c/")), "/a/c");
    assert_eq!(abspath(Path::new("/..")), "/");
    let _g = EnvGuard::new();
    let cwd = env::current_dir().unwrap();
    assert_eq!(abspath(Path::new("x/./y/..")), cwd.join("x").to_string_lossy());
}

#[test]
fn days_from_civil_matches_known_dates() {
    assert_eq!(days_from_civil(1970, 1, 1), 0);
    assert_eq!(days_from_civil(2000, 3, 1), 11017);
    assert_eq!(days_from_civil(2024, 2, 29), 19782);
    assert_eq!(days_from_civil(1969, 12, 31), -1);
    assert_eq!(days_from_civil(-1, 1, 1), -719893);
}

#[test]
fn parse_iso_ms_handles_fraction_and_offsets() {
    assert_eq!(parse_iso_ms("1970-01-01T00:00:00Z"), Some(0.0));
    assert_eq!(parse_iso_ms("1970-01-01T00:00:01.5Z"), Some(1500.0));
    assert_eq!(parse_iso_ms("1970-01-01T00:00:00.123456"), Some(123.456));
    assert_eq!(parse_iso_ms("1970-01-01T07:00:00+07:00"), Some(0.0));
    assert_eq!(parse_iso_ms("1970-01-01T00:00:00-0130"), Some(5_400_000.0));
    assert_eq!(parse_iso_ms("2024-02-29T12:34:56Z"), Some((19782.0 * 86400.0 + 45296.0) * 1000.0));
    assert_eq!(parse_iso_ms("1970-01-01T07:00:00+07"), Some(0.0), "hour-only offset");
    assert_eq!(parse_iso_ms("1970-01-01T00:00:00-0130"), Some(5_400_000.0));
    assert_eq!(parse_iso_ms("1970-01-01T00:00:00+0"), None, "truncated offset");
}

#[test]
fn parse_iso_ms_rejects_short_or_non_numeric() {
    assert_eq!(parse_iso_ms("2024-01-01"), None);
    assert_eq!(parse_iso_ms("abcd-01-01T00:00:00Z"), None);
    assert_eq!(parse_iso_ms("2024-01-01T00:xx:00Z"), None);
    assert_eq!(parse_iso_ms("2024-01-01T00:00:00+ab:00"), None);
}

#[test]
fn parse_ts_accepts_numbers_and_iso_strings() {
    assert_eq!(parse_ts(None), None);
    assert_eq!(parse_ts(Some(&json!(12.5))), Some(12.5));
    assert_eq!(parse_ts(Some(&json!("1970-01-01T00:00:02Z"))), Some(2000.0));
    assert_eq!(parse_ts(Some(&json!("nope"))), None);
    assert_eq!(parse_ts(Some(&json!(true))), None);
}

#[test]
fn prune_scopes_keeps_only_fresh_entries() {
    let now = parse_iso_ms("2026-12-18T00:00:00Z").unwrap();
    let scopes = json!({
        "recent": {"lastInjectedAt": now - 1000.0},
        "stale": {"lastInjectedAt": now - RECENT_TTL_MS - 1.0},
        "pending": {"pendingAt": now - 1000.0},
        "stale-pending": {"pendingAt": now - PENDING_TTL_MS - 1.0},
        "iso-old": {"lastInjectedAt": "2000-01-01T00:00:00Z"},
        "not-object": 5,
        "empty": {},
        "far-future": {"lastInjectedAt": now + 1.0e9},
        "skew": {"lastInjectedAt": now + 1000.0}
    });
    let fresh = prune_scopes(Some(&scopes), now);
    let mut keys: Vec<&str> = fresh.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["pending", "recent", "skew"]);
    assert!(prune_scopes(None, now).is_empty());
    assert!(prune_scopes(Some(&json!([1, 2])), now).is_empty());
}

const MARKER_LINE: &str = "## **[IMPORTANT] Consider Modularization:**";

#[test]
fn transcript_detection_requires_marker_and_scope_line() {
    let td = TempDir::new("transcript");
    let p = |name: &str| td.join(name).to_string_lossy().into_owned();
    assert!(!was_transcript_recently_injected("", "/x"));
    assert!(!was_transcript_recently_injected("/dev/null", "/x"));
    assert!(!was_transcript_recently_injected(&p("missing.jsonl"), "/x"));
    td.write("empty.jsonl", "");
    assert!(!was_transcript_recently_injected(&p("empty.jsonl"), "/x"));
    td.write("nomarker.jsonl", "- CWD: /x\n");
    assert!(!was_transcript_recently_injected(&p("nomarker.jsonl"), "/x"));
    td.write("cwd.jsonl", &format!("{MARKER_LINE}\n  - CWD: /x  \n"));
    assert!(was_transcript_recently_injected(&p("cwd.jsonl"), "/x"));
    assert!(!was_transcript_recently_injected(&p("cwd.jsonl"), "/other"));
    td.write("wd.jsonl", &format!("- Working directory: /x\n{MARKER_LINE}\n"));
    assert!(was_transcript_recently_injected(&p("wd.jsonl"), "/x"));
}

#[test]
fn transcript_detection_only_scans_recent_tail() {
    let td = TempDir::new("transcript-tail");
    let filler = "filler line\n".repeat(200);
    td.write("old.jsonl", &format!("{MARKER_LINE}\n- CWD: /x\n{filler}"));
    assert!(!was_transcript_recently_injected(&td.join("old.jsonl").to_string_lossy(), "/x"), "marker older than 150 lines");
    let big = "y".repeat(100) + "\n";
    td.write("big.jsonl", &format!("{}{MARKER_LINE}\n- CWD: /x\n", big.repeat(1000)));
    assert!(was_transcript_recently_injected(&td.join("big.jsonl").to_string_lossy(), "/x"), "seeks to last 64KB");
}

#[test]
fn session_state_path_lives_in_temp_dir() {
    let _g = EnvGuard::new();
    assert_eq!(session_state_path("abc"), env::temp_dir().join("session-abc.json"));
}

#[test]
fn reserve_without_session_only_consults_transcript() {
    let td = TempDir::new("reserve-nosid");
    let _g = EnvGuard::new();
    assert!(reserve_and_mark_scope("", "/scope", ""));
    assert!(reserve_and_mark_scope("", "/scope", ""), "no session state -> always allowed");
    td.write("t.jsonl", &format!("{MARKER_LINE}\n- CWD: /scope\n"));
    assert!(!reserve_and_mark_scope("", "/scope", &td.join("t.jsonl").to_string_lossy()));
}

#[test]
fn reserve_marks_scope_once_within_ttl() {
    let _g = EnvGuard::new();
    let sid = unique("reserve");
    let sf = SessionFile::new(&sid);
    assert!(reserve_and_mark_scope(&sid, "/scope", ""));
    let state = sf.json();
    let ts = state["devRulesReminder"]["scopes"]["/scope"]["lastInjectedAt"].as_f64().expect("timestamp");
    assert!((now_ms() - ts).abs() < 60_000.0);
    assert!(!reserve_and_mark_scope(&sid, "/scope", ""), "second call inside TTL is suppressed");
    assert!(reserve_and_mark_scope(&sid, "/other", ""), "scopes are independent");
}

#[test]
fn reserve_prunes_stale_scopes_and_preserves_other_state() {
    let _g = EnvGuard::new();
    let sid = unique("reserve-prune");
    let sf = SessionFile::new(&sid);
    let now = now_ms();
    let seed = json!({
        "other": 1,
        "devRulesReminder": {"extra": "keep", "scopes": {
            "/stale": {"lastInjectedAt": now - RECENT_TTL_MS - 5000.0},
            "/pending": {"pendingAt": now - 1000.0},
            "/x": {"lastInjectedAt": "2000-01-01T00:00:00Z", "pendingAt": now - PENDING_TTL_MS - 5000.0, "note": "n"}
        }}
    });
    fs::write(&sf.0, seed.to_string()).unwrap();
    assert!(reserve_and_mark_scope(&sid, "/x", ""));
    let st = sf.json();
    assert_eq!(st["other"], 1);
    assert_eq!(st["devRulesReminder"]["extra"], "keep");
    let scopes = st["devRulesReminder"]["scopes"].as_object().unwrap();
    let mut keys: Vec<&str> = scopes.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["/pending", "/x"]);
    assert!(scopes["/x"].get("pendingAt").is_none(), "pendingAt cleared once injected");
    assert!(scopes["/x"]["lastInjectedAt"].is_number());
    assert!(!reserve_and_mark_scope(&sid, "/pending", ""), "pending reservation blocks injection");
}

#[test]
fn reserve_recovers_from_corrupt_state_and_honours_transcript() {
    let td = TempDir::new("reserve-corrupt");
    let _g = EnvGuard::new();
    let sid = unique("reserve-corrupt");
    let sf = SessionFile::new(&sid);
    fs::write(&sf.0, "{broken").unwrap();
    assert!(reserve_and_mark_scope(&sid, "/a", ""));
    assert!(sf.json()["devRulesReminder"]["scopes"]["/a"].is_object());
    fs::write(&sf.0, "[1,2]").unwrap();
    assert!(reserve_and_mark_scope(&sid, "/a", ""), "non-object state is reset");
    td.write("t.jsonl", &format!("{MARKER_LINE}\n- CWD: /b\n"));
    assert!(!reserve_and_mark_scope(&sid, "/b", &td.join("t.jsonl").to_string_lossy()), "already in transcript");
    assert!(sf.json()["devRulesReminder"]["scopes"]["/b"].is_object(), "scope still marked");
}
