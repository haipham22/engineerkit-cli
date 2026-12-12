use std::env;
use std::path::Path;
use std::sync::OnceLock;

pub const RESET: &str = "\x1b[0m";
pub const BOLD: &str = "\x1b[1m";
pub const DIM: &str = "\x1b[2m";
pub const RED: &str = "\x1b[31m";
pub const GREEN: &str = "\x1b[32m";
pub const YELLOW: &str = "\x1b[33m";
pub const CYAN: &str = "\x1b[36m";
pub const B_RED: &str = "\x1b[1;31m";
pub const B_GREEN: &str = "\x1b[1;32m";
pub const B_YELLOW: &str = "\x1b[1;33m";
pub const B_BLUE: &str = "\x1b[1;34m";
pub const B_MAGENTA: &str = "\x1b[1;35m";
pub const B_CYAN: &str = "\x1b[1;36m";

pub fn use_color() -> bool {
    static EN: OnceLock<bool> = OnceLock::new();
    *EN.get_or_init(|| {
        if let Ok(v) = env::var("EK_COLOR") {
            let low = v.trim().to_ascii_lowercase();
            if matches!(low.as_str(), "0" | "false" | "never" | "off") { return false; }
            if matches!(low.as_str(), "1" | "true" | "always" | "on") { return true; }
        }
        if env::var("NO_COLOR").ok().is_some_and(|s| !s.is_empty()) {
            return false;
        }
        env::var_os("TERM").and_then(|t| t.into_string().ok()).as_deref() != Some("dumb")
    })
}

pub fn paint(code: &str, text: &str) -> String {
    if use_color() { format!("{code}{text}{RESET}") } else { text.to_string() }
}

pub fn badge(color_code: &str, icon: &str, label: &str) -> String {
    if use_color() {
        format!("{color_code}{icon} {label:<7}{RESET}")
    } else {
        format!("{icon} {label}")
    }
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

pub fn fmt_delta(added: usize, removed: usize) -> String {
    if use_color() {
        format!("{GREEN}+{added}{RESET} / {RED}-{removed}{RESET} lines")
    } else {
        format!("+{added}/-{removed} lines")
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

fn trunc_line(s: &str, max_c: usize) -> String {
    let clean = s.trim_end();
    if clean.chars().count() <= max_c {
        clean.to_string()
    } else {
        let head: String = clean.chars().take(max_c).collect();
        format!("{head}…")
    }
}

pub fn mini_diff(old_text: &str, new_text: &str, max_each: usize) -> String {
    let old_l: Vec<&str> = old_text.lines().collect();
    let new_l: Vec<&str> = new_text.lines().collect();
    let mut pre = 0usize;
    while pre < old_l.len() && pre < new_l.len() && old_l[pre] == new_l[pre] {
        pre += 1;
    }
    let mut suf = 0usize;
    while old_l.len().saturating_sub(suf) > pre
        && new_l.len().saturating_sub(suf) > pre
        && old_l[old_l.len() - 1 - suf] == new_l[new_l.len() - 1 - suf]
    {
        suf += 1;
    }
    let rem = &old_l[pre..old_l.len().saturating_sub(suf)];
    let add = &new_l[pre..new_l.len().saturating_sub(suf)];
    let mut out = Vec::new();
    for l in rem.iter().take(max_each) {
        out.push(paint(RED, &format!("  - {}", trunc_line(l, 92))));
    }
    if rem.len() > max_each {
        out.push(paint(DIM, &format!("    … ({} more removed)", rem.len() - max_each)));
    }
    for l in add.iter().take(max_each) {
        out.push(paint(GREEN, &format!("  + {}", trunc_line(l, 92))));
    }
    if add.len() > max_each {
        out.push(paint(DIM, &format!("    … ({} more added)", add.len() - max_each)));
    }
    out.join("\n")
}
