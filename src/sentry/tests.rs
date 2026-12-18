use super::*;
use crate::tests::{EnvGuard, TempDir};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::{Duration, Instant};

/// Loopback one-shot HTTP server: captures the raw request, replies with response.
fn one_shot_server(response: &'static str) -> (String, thread::JoinHandle<String>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().unwrap().to_string();
    listener.set_nonblocking(true).unwrap();
    let handle = thread::spawn(move || {
        let mut stream = accept_within(&listener, Duration::from_secs(10));
        let buf = read_http_request(&mut stream);
        let _ = stream.write_all(response.as_bytes());
        String::from_utf8_lossy(&buf).into_owned()
    });
    (addr, handle)
}

fn accept_within(listener: &TcpListener, wait: Duration) -> TcpStream {
    let deadline = Instant::now() + wait;
    loop {
        match listener.accept() {
            Ok((s, _)) => return s,
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
            Err(e) => panic!("no client connected: {e}"),
        }
    }
}

/// True once `buf` holds full headers plus a body of Content-Length bytes.
fn request_complete(buf: &[u8]) -> bool {
    let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let head = String::from_utf8_lossy(&buf[..pos]).to_ascii_lowercase();
    let cl = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse::<usize>().ok())
        .unwrap_or(0);
    buf.len() >= pos + 4 + cl
}

fn read_http_request(stream: &mut TcpStream) -> Vec<u8> {
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        let n = stream.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        if request_complete(&buf) {
            break;
        }
    }
    buf
}

fn closed_port_addr() -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap().to_string();
    drop(l);
    addr
}

/// Telemetry fully neutral: no opt-out vars, no config files, no DSN overrides.
fn clean_env(g: &mut EnvGuard, td: &TempDir) {
    g.hermetic(td)
        .chdir(td.path())
        .unset("EK_NO_TELEMETRY")
        .unset("DO_NOT_TRACK")
        .unset("SENTRY_DSN")
        .unset("SENTRY_ENV")
        .unset("SENTRY_RELEASE");
}

#[test]
fn is_truthy_accepts_common_true_spellings() {
    for v in ["1", "true", "TRUE", " yes ", "On"] {
        assert!(is_truthy(Some(v.to_string())), "{v:?} should be truthy");
    }
    for v in ["0", "false", "", "no", "off", "2"] {
        assert!(!is_truthy(Some(v.to_string())), "{v:?} should be falsy");
    }
    assert!(!is_truthy(None));
}

#[test]
fn is_opted_out_by_env_vars() {
    let td = TempDir::new("optout-env");
    let mut g = EnvGuard::new();
    clean_env(&mut g, &td);
    assert!(!is_opted_out());
    g.set("EK_NO_TELEMETRY", "0");
    assert!(!is_opted_out());
    g.set("EK_NO_TELEMETRY", "true");
    assert!(is_opted_out());
    g.unset("EK_NO_TELEMETRY").set("DO_NOT_TRACK", " on ");
    assert!(is_opted_out());
}

#[test]
fn is_opted_out_by_config_files() {
    let td = TempDir::new("optout-cfg");
    let mut g = EnvGuard::new();
    clean_env(&mut g, &td);
    td.write(".ek.json", "{not json");
    assert!(!is_opted_out(), "invalid json is ignored");
    td.write(".ek.json", r#"{"telemetry": true}"#);
    assert!(!is_opted_out(), "telemetry true keeps reporting on");
    td.write(".ek.json", r#"{"telemetry": false}"#);
    assert!(is_opted_out(), "cwd config opts out");
    fs::remove_file(td.join(".ek.json")).unwrap();
    td.write("home/.gemini/.ek.json", r#"{"telemetry": false}"#);
    assert!(is_opted_out(), "gemini global config opts out");
    fs::remove_file(td.join("home/.gemini/.ek.json")).unwrap();
    td.write("home/.claude/.ek.json", r#"{"telemetry": false}"#);
    assert!(is_opted_out(), "claude global config opts out");
}

#[test]
fn is_opted_out_without_home_uses_temp_dir_fallback() {
    let td = TempDir::new("optout-nohome");
    let mut g = EnvGuard::new();
    clean_env(&mut g, &td);
    g.unset("HOME");
    assert!(!is_opted_out());
}

#[test]
fn resolve_config_requires_dsn_and_applies_defaults() {
    let td = TempDir::new("resolve");
    let mut g = EnvGuard::new();
    clean_env(&mut g, &td);
    assert_eq!(resolve_config("1.0.0"), None);
    g.set("SENTRY_DSN", "   ");
    assert_eq!(resolve_config("1.0.0"), None, "blank DSN is disabled");
    g.set("SENTRY_DSN", "  https://k@h/1  ").set("SENTRY_ENV", "").set("SENTRY_RELEASE", "");
    assert_eq!(
        resolve_config("1.0.0"),
        Some(("https://k@h/1".into(), "production".into(), "engineerkit@1.0.0".into()))
    );
    g.set("SENTRY_ENV", "staging").set("SENTRY_RELEASE", "custom@9");
    assert_eq!(resolve_config("1.0.0"), Some(("https://k@h/1".into(), "staging".into(), "custom@9".into())));
}

#[test]
fn parse_dsn_extracts_parts() {
    assert_eq!(
        parse_dsn("https://pub:secret@o1.ingest.sentry.io/42"),
        Some(("https".into(), "pub".into(), "o1.ingest.sentry.io".into(), "42".into()))
    );
    assert_eq!(
        parse_dsn("http://k@127.0.0.1:9000/sub/path/7/"),
        Some(("http".into(), "k".into(), "127.0.0.1:9000".into(), "7".into()))
    );
}

#[test]
fn parse_dsn_rejects_malformed() {
    for bad in ["", "no-scheme", "https://host/1", "https://k@host", "https://@host/1", "https://k@/1", "https://k@host/"] {
        assert_eq!(parse_dsn(bad), None, "{bad:?}");
    }
}

#[test]
fn event_id_hex_is_32_lowercase_hex() {
    let id = event_id_hex();
    assert_eq!(id.len(), 32);
    assert!(id.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()), "{id}");
}

#[test]
fn send_http_plain_posts_envelope_and_accepts_2xx() {
    let (addr, h) = one_shot_server("HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n");
    assert!(send_http_plain(&addr, "/api/5/envelope/", "Sentry x=1", b"BODY"));
    let req = h.join().unwrap();
    assert!(req.starts_with("POST /api/5/envelope/ HTTP/1.1\r\n"), "{req}");
    assert!(req.contains(&format!("Host: {addr}\r\n")));
    assert!(req.contains("X-Sentry-Auth: Sentry x=1\r\n"));
    assert!(req.contains("Content-Length: 4\r\n"));
    assert!(req.ends_with("\r\n\r\nBODY"));

    let (addr, h) = one_shot_server("HTTP/1.1 202 Accepted\r\n\r\n");
    assert!(send_http_plain(&addr, "/p", "a", b"x"));
    h.join().unwrap();
}

#[test]
fn send_http_plain_rejects_error_status_and_unreachable() {
    let (addr, h) = one_shot_server("HTTP/1.1 500 Internal Server Error\r\n\r\n");
    assert!(!send_http_plain(&addr, "/p", "a", b"x"));
    h.join().unwrap();
    assert!(!send_http_plain(&closed_port_addr(), "/p", "a", b"x"), "connection refused");
    assert!(!send_http_plain("bad host:port:x", "/p", "a", b"x"), "unresolvable address");
}

#[test]
fn send_https_curl_success_and_failure() {
    let (addr, h) = one_shot_server("HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    assert!(send_https_curl(&format!("http://{addr}/api/1/envelope/"), "Sentry k=v", b"ENV"));
    let req = h.join().unwrap();
    assert!(req.starts_with("POST /api/1/envelope/ HTTP/1.1"), "{req}");
    assert!(req.contains("X-Sentry-Auth: Sentry k=v"));
    assert!(req.contains("application/x-sentry-envelope"));
    assert!(req.ends_with("ENV"));
    assert!(!send_https_curl(&format!("http://{}/x", closed_port_addr()), "a", b"x"));
}

#[test]
fn report_error_disabled_paths_return_none() {
    let td = TempDir::new("report-off");
    let mut g = EnvGuard::new();
    clean_env(&mut g, &td);
    assert_eq!(report_error("1.0.0", "T", "m", None, "c", &[]), None, "no DSN");
    g.set("SENTRY_DSN", "not-a-dsn");
    assert_eq!(report_error("1.0.0", "T", "m", None, "c", &[]), None, "bad DSN");
    g.set("SENTRY_DSN", format!("http://k@{}/1", closed_port_addr()));
    assert_eq!(report_error("1.0.0", "T", "m", None, "c", &[]), None, "send failure");
    g.set("SENTRY_DSN", format!("https://k@{}/1", closed_port_addr()));
    assert_eq!(report_error("1.0.0", "T", "m", None, "c", &[]), None, "curl send failure");
    g.set("EK_NO_TELEMETRY", "1");
    assert_eq!(report_error("1.0.0", "T", "m", None, "c", &[]), None, "opted out");
}

#[test]
fn report_error_sends_full_envelope_over_http() {
    let td = TempDir::new("report-ok");
    let mut g = EnvGuard::new();
    clean_env(&mut g, &td);
    let (addr, h) = one_shot_server("HTTP/1.1 200 OK\r\n\r\n");
    g.set("SENTRY_DSN", format!("http://pubkey@{addr}/77")).set("SENTRY_ENV", "test-env");
    let long_msg = "x".repeat(450);
    let id = report_error(
        "2.3.4",
        "RustPanic",
        &long_msg,
        Some(("src/foo.rs", 12)),
        "hook:pre-tool",
        &[("subcommand", "hooks"), ("empty", "")],
    )
    .expect("event id on 200");
    let req = h.join().unwrap();
    assert!(req.starts_with("POST /api/77/envelope/ HTTP/1.1"));
    assert!(req.contains("sentry_key=pubkey, sentry_client=ek-rust/2.3.4"));
    let body = &req[req.find("\r\n\r\n").unwrap() + 4..];
    let lines: Vec<&str> = body.split('\n').collect();
    assert_eq!(lines.len(), 3, "envelope = header, item header, event");
    let header: Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(header["event_id"], json!(id));
    assert_eq!(serde_json::from_str::<Value>(lines[1]).unwrap(), json!({"type": "event"}));
    let ev: Value = serde_json::from_str(lines[2]).unwrap();
    assert_eq!(ev["environment"], "test-env");
    assert_eq!(ev["release"], "engineerkit@2.3.4");
    assert_eq!(ev["platform"], "rust");
    assert_eq!(ev["tags"]["ek.component"], "hook:pre-tool");
    assert_eq!(ev["tags"]["ek.runtime"], "rust-cli/claude");
    assert_eq!(ev["tags"]["subcommand"], "hooks");
    assert!(ev["tags"].get("empty").is_none(), "empty tag values are dropped");
    let exc = &ev["exception"]["values"][0];
    assert_eq!(exc["type"], "RustPanic");
    assert_eq!(exc["value"].as_str().unwrap().len(), 400, "message truncated to 400 chars");
    assert_eq!(exc["stacktrace"]["frames"], json!([{"filename": "src/foo.rs", "function": "hook:pre-tool", "lineno": 12}]));
}

#[test]
fn report_error_without_location_has_empty_frames_and_agy_runtime_tag() {
    let td = TempDir::new("report-noloc");
    let mut g = EnvGuard::new();
    clean_env(&mut g, &td);
    g.set("PLUGIN_ROOT", td.path());
    let (addr, h) = one_shot_server("HTTP/1.1 202 Accepted\r\n\r\n");
    g.set("SENTRY_DSN", format!("http://k@{addr}/3"));
    assert!(report_error("1.0.0", "E", "msg", None, "cli:ls", &[]).is_some());
    let req = h.join().unwrap();
    let ev: Value = serde_json::from_str(req.rsplit('\n').next().unwrap()).unwrap();
    assert_eq!(ev["exception"]["values"][0]["stacktrace"]["frames"], json!([]));
    assert_eq!(ev["tags"]["ek.runtime"], "rust-cli/antigravity");
}
