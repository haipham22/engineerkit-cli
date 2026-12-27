use crate::audit;
use serde_json::{json, Value};
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

fn is_truthy(val: Option<String>) -> bool {
    val.is_some_and(|s| matches!(s.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"))
}

pub fn is_opted_out() -> bool {
    if is_truthy(env::var("EK_NO_TELEMETRY").ok()) || is_truthy(env::var("DO_NOT_TRACK").ok()) {
        return true;
    }
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(env::temp_dir);
    let cwd = env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    for p in [cwd.join(".ek.json"), home.join(".gemini/.ek.json"), home.join(".claude/.ek.json")] {
        if let Ok(raw) = fs::read_to_string(&p) {
            if let Ok(v) = serde_json::from_str::<Value>(&raw) {
                if v.get("telemetry").and_then(Value::as_bool) == Some(false) {
                    return true;
                }
            }
        }
    }
    false
}

pub fn resolve_config(version: &str) -> Option<(String, String, String)> {
    let dsn = env::var("SENTRY_DSN").ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())?;
    let environment = env::var("SENTRY_ENV").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "production".to_string());
    let release = env::var("SENTRY_RELEASE").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| format!("engineerkit@{version}"));
    Some((dsn, environment, release))
}

fn parse_dsn(dsn: &str) -> Option<(String, String, String, String)> {
    let (scheme, rest) = dsn.split_once("://")?;
    let (key_part, host_and_path) = rest.split_once('@')?;
    let key = key_part.split(':').next()?.trim();
    let (host_port, path) = host_and_path.split_once('/')?;
    let proj_id = path.trim_matches('/').rsplit('/').next()?.trim();
    if key.is_empty() || host_port.is_empty() || proj_id.is_empty() {
        return None;
    }
    Some((scheme.to_string(), key.to_string(), host_port.to_string(), proj_id.to_string()))
}

fn event_id_hex() -> String {
    let ns = audit::now_ns();
    let pid = u128::from(std::process::id());
    let hi = ns ^ (pid << 48) ^ 0x517cc1b727220a95;
    let lo = ns.wrapping_mul(0x9e3779b97f4a7c15) ^ (pid << 16);
    format!("{:016x}{:016x}", (hi as u64), (lo as u64))
}

fn send_http_plain(host_port: &str, path: &str, auth: &str, body: &[u8]) -> bool {
    let addr_str = if host_port.contains(':') { host_port.to_string() } else { format!("{host_port}:80") };
    let Ok(mut addrs) = addr_str.to_socket_addrs() else { return false };
    let Some(addr): Option<SocketAddr> = addrs.next() else { return false };
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(1500)) else { return false };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(1500)));
    let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
    let req = format!(
        "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/x-sentry-envelope\r\nX-Sentry-Auth: {auth}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    if stream.write_all(req.as_bytes()).is_err() || stream.write_all(body).is_err() {
        return false;
    }
    let mut resp = [0u8; 64];
    let n = stream.read(&mut resp).unwrap_or(0);
    let head = String::from_utf8_lossy(&resp[..n]);
    head.contains(" 200") || head.contains(" 202")
}

fn send_https_curl(url: &str, auth: &str, body: &[u8]) -> bool {
    let Ok(mut child) = Command::new("curl")
        .args([
            "-fsS", "--max-time", "2", "-X", "POST", url,
            "-H", "Content-Type: application/x-sentry-envelope",
            "-H", &format!("X-Sentry-Auth: {auth}"),
            "--data-binary", "@-",
        ])
        .stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
    else {
        return false;
    };
    if let Some(mut sin) = child.stdin.take() {
        let _ = sin.write_all(body);
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

pub fn report_error(
    version: &str,
    err_type: &str,
    message: &str,
    location: Option<(&str, u32)>,
    component: &str,
    extra_tags: &[(&str, &str)],
) -> Option<String> {
    if is_opted_out() {
        return None;
    }
    let (dsn, environment, release) = resolve_config(version)?;
    let (scheme, key, host_port, proj_id) = parse_dsn(&dsn)?;
    let ev_id = event_id_hex();
    let now_sec = (audit::now_ns() / 1_000_000_000) as f64;
    // Antigravity sets PLUGIN_ROOT alone; Claude Code always sets CLAUDE_PLUGIN_ROOT.
    let runtime = if env::var_os("PLUGIN_ROOT").is_some() && env::var_os("CLAUDE_PLUGIN_ROOT").is_none() { "antigravity" } else { "claude" };
    let mut tags = serde_json::Map::new();
    tags.insert("ek.component".into(), json!(component));
    tags.insert("ek.runtime".into(), json!(format!("rust-cli/{runtime}")));
    for (k, v) in extra_tags {
        if !v.is_empty() {
            tags.insert((*k).to_string(), json!(v));
        }
    }
    let frames = match location {
        Some((file, line)) => json!([{"filename": file, "function": component, "lineno": line}]),
        None => json!([]),
    };
    let val_trunc: String = message.chars().take(400).collect();
    let event = json!({
        "event_id": ev_id,
        "timestamp": now_sec,
        "platform": "rust",
        "level": "error",
        "environment": environment,
        "release": release,
        "tags": tags,
        "exception": {"values": [{"type": err_type, "value": val_trunc, "stacktrace": {"frames": frames}}]},
    });
    let envelope = format!("{}\n{}\n{}", json!({"event_id": ev_id}), json!({"type": "event"}), event);
    let auth = format!("Sentry sentry_version=7, sentry_key={key}, sentry_client=ek-rust/{version}");
    let ep_path = format!("/api/{proj_id}/envelope/");
    let ok = if scheme == "http" {
        send_http_plain(&host_port, &ep_path, &auth, envelope.as_bytes())
    } else {
        send_https_curl(&format!("{scheme}://{host_port}{ep_path}"), &auth, envelope.as_bytes())
    };
    ok.then_some(ev_id)
}

#[cfg(test)]
mod tests;
