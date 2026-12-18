use std::env;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};

pub const RESET: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
pub const DIM: &str = "\x1b[2m";
pub const RED: &str = "\x1b[31m";
pub const GREEN: &str = "\x1b[32m";
pub const YELLOW: &str = "\x1b[33m";
pub const CYAN: &str = "\x1b[36m";
pub const B_YELLOW: &str = "\x1b[1;33m";
pub const B_BLUE: &str = "\x1b[1;34m";
pub const B_CYAN: &str = "\x1b[1;36m";

// 0 = env/default (off), 1 = forced off via CLI flag, 2 = forced on via CLI flag.
static COLOR_OVERRIDE: AtomicU8 = AtomicU8::new(0);
static DIFF_OVERRIDE: AtomicU8 = AtomicU8::new(0);

pub fn set_color_override(on: bool) {
    COLOR_OVERRIDE.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

pub fn set_diff_override(on: bool) {
    DIFF_OVERRIDE.store(if on { 2 } else { 1 }, Ordering::Relaxed);
}

pub fn consume_display_flag(arg: &str) -> bool {
    match arg {
        "--color" => { set_color_override(true); true }
        "--no-color" => { set_color_override(false); true }
        "--diff" => { set_diff_override(true); true }
        "--no-diff" => { set_diff_override(false); true }
        _ => false,
    }
}

fn parse_bool_env(name: &str) -> Option<bool> {
    let v = env::var(name).ok()?;
    match v.trim().to_ascii_lowercase().as_str() {
        "0" | "false" | "never" | "off" => Some(false),
        "1" | "true" | "always" | "on" => Some(true),
        _ => None,
    }
}

pub fn use_color() -> bool {
    match COLOR_OVERRIDE.load(Ordering::Relaxed) {
        1 => return false,
        2 => return true,
        _ => {}
    }
    if let Some(v) = parse_bool_env("EK_COLOR") {
        return v;
    }
    if env::var("NO_COLOR").ok().is_some_and(|s| !s.is_empty()) {
        return false;
    }
    false
}

pub fn use_diff() -> bool {
    match DIFF_OVERRIDE.load(Ordering::Relaxed) {
        1 => return false,
        2 => return true,
        _ => {}
    }
    parse_bool_env("EK_DIFF").unwrap_or(false)
}

pub fn paint(code: &str, text: &str) -> String {
    if use_color() { format!("{code}{text}{RESET}") } else { text.to_string() }
}

pub fn badge(color_code: &str, icon: &str, label: &str) -> String {
    if use_color() {
        format!("{color_code}{icon} {label:<7}{RESET}")
    } else {
        label.to_string()
    }
}

pub fn gutter(lineno: usize, width: usize) -> String {
    if use_color() {
        paint(DIM, &format!("{lineno:>width$}│"))
    } else {
        format!("{lineno:>width$}:")
    }
}

pub fn tip_line(msg: &str) -> String {
    if use_color() {
        paint(YELLOW, &format!("  ↳ tip: {msg}"))
    } else {
        format!("tip: {msg}")
    }
}

pub fn sep_dot() -> &'static str {
    if use_color() { " · " } else { ", " }
}

pub fn fmt_path(raw: &str) -> String {
    let p = Path::new(raw);
    let base = p.file_name().and_then(|n| n.to_str()).unwrap_or(raw);
    let dir = p.parent().and_then(|d| d.to_str()).unwrap_or("");
    let short_dir = if dir.is_empty() || dir == "." {
        String::new()
    } else {
        let segs: Vec<&str> = dir.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
        let tail = if segs.len() > 2 { segs[segs.len() - 2..].join("/") } else { segs.join("/") };
        format!("{tail}/")
    };
    if use_color() {
        format!("{DIM}{short_dir}{RESET}{BOLD}{CYAN}{base}{RESET}")
    } else {
        format!("{short_dir}{base}")
    }
}

pub fn fmt_bytes(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes}B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1}KB", (bytes as f64) / 1024.0)
    } else {
        format!("{:.1}MB", (bytes as f64) / (1024.0 * 1024.0))
    }
}

#[cfg(test)]
pub(crate) mod tests_support;
#[cfg(test)]
mod tests;
