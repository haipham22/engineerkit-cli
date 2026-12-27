use serde_json::Value;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 10 * 1024 * 1024;

pub fn now_sec_ms() -> f64 {
    let dur = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    (dur.as_secs_f64() * 1000.0).round() / 1000.0
}

pub fn now_ns() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos()
}

pub fn metrics_dir() -> PathBuf {
    if let Ok(explicit) = env::var("EK_FILE_METRICS_DIR") {
        if !explicit.is_empty() {
            return PathBuf::from(explicit);
        }
    }
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(env::temp_dir);
    home.join(".cache").join("ek-file-metrics")
}

pub fn append_jsonl(filename: &str, row: &Value) {
    let dir = metrics_dir();
    if fs::create_dir_all(&dir).is_err() {
        return;
    }
    let path = dir.join(filename);
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() >= MAX_LOG_BYTES {
            let rotated = dir.join(format!("{filename}.1"));
            let _ = fs::rename(&path, rotated);
        }
    }
    if let Ok(mut fh) = OpenOptions::new().create(true).append(true).open(&path) {
        if let Ok(line) = serde_json::to_string(row) {
            let _ = writeln!(fh, "{line}");
        }
    }
}

#[cfg(test)]
mod tests;
