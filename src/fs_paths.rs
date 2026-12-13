use serde_json::Value;
use std::env;
use std::fs;
use std::path::{Component, Path, PathBuf};

pub const BINARY_EXTS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".gif", ".webp", ".bmp", ".ico", ".tiff", ".pdf", ".mp3", ".wav",
    ".ogg", ".flac", ".mp4", ".webm", ".mov", ".avi", ".gz", ".7z", ".woff", ".woff2", ".ttf", ".otf",
];
const ARCHIVE_EXTS: &[&str] = &[".zip", ".tar", ".tgz", ".tbz2", ".txz", ".jar", ".whl"];

pub fn is_archive_path(path: &str) -> bool {
    let low = path.to_lowercase();
    low.ends_with(".tar.gz") || low.ends_with(".tar.bz2") || low.ends_with(".tar.xz")
        || ARCHIVE_EXTS.iter().any(|e| low.ends_with(e))
}

pub fn has_binary_ext(path: &str) -> bool {
    let low = path.to_lowercase();
    BINARY_EXTS.iter().any(|ext| low.ends_with(ext))
}

// Resolves existing parent symlinks (e.g. macOS /var -> /private/var) even when leaf does not exist yet.
pub fn realpath_soft(path: &Path) -> PathBuf {
    if let Ok(c) = fs::canonicalize(path) {
        return c;
    }
    let mut norm = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => { norm.pop(); }
            other => norm.push(other.as_os_str()),
        }
    }
    let (mut tail, mut cur) = (Vec::new(), norm.as_path());
    while let Some(parent) = cur.parent() {
        if let Some(name) = cur.file_name() {
            tail.push(name.to_os_string());
        }
        if let Ok(mut base) = fs::canonicalize(parent) {
            for seg in tail.into_iter().rev() {
                base.push(seg);
            }
            return base;
        }
        cur = parent;
    }
    norm
}

pub fn is_under(path: &Path, root: &Path) -> bool {
    path == root || path.starts_with(root)
}

pub fn short_fs_path(path: &str, roots: &[PathBuf]) -> String {
    let real = realpath_soft(Path::new(path));
    for root in roots {
        if real == *root {
            return ".".into();
        }
        if let Ok(rel) = real.strip_prefix(root) {
            return rel.to_string_lossy().into_owned();
        }
    }
    path.to_string()
}

pub fn cli_display_path(path: &str, cwd: &Path) -> String {
    let real_cwd = realpath_soft(cwd);
    let rel = short_fs_path(path, &[real_cwd]);
    if !rel.starts_with("/") { rel } else { realpath_soft(Path::new(path)).to_string_lossy().into_owned() }
}

pub fn resolve_in_roots(raw: &str, cwd: &Path, roots: &[PathBuf]) -> Option<String> {
    if raw.is_empty() || raw == "-" || raw.contains(['*', '?', '[', ']']) {
        return None;
    }
    let exp = if let Some(rest) = raw.strip_prefix("~/") {
        env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(env::temp_dir).join(rest)
    } else if Path::new(raw).is_absolute() {
        PathBuf::from(raw)
    } else {
        cwd.join(raw)
    };
    let real = realpath_soft(&exp);
    let s1 = exp.to_string_lossy();
    let s2 = real.to_string_lossy();
    if s1.contains("/.gemini/") || s2.contains("/.gemini/") {
        return None;
    }
    roots.iter().any(|r| is_under(&real, r)).then(|| s2.into_owned())
}

fn expand_home(raw: &str) -> PathBuf {
    if let Some(rest) = raw.strip_prefix("~/") {
        return env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(env::temp_dir).join(rest);
    }
    PathBuf::from(raw)
}

fn clean_roots(items: &[String], skip_flags: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    for raw in items {
        let t = raw.trim();
        if t.is_empty() || (skip_flags && (t.starts_with('-') || !t.starts_with(['/', '~']))) {
            continue;
        }
        if let Ok(real) = fs::canonicalize(expand_home(t)) {
            if real.is_dir() && !out.contains(&real) {
                out.push(real);
            }
        }
    }
    out
}

pub fn discover_filesystem_roots() -> Vec<PathBuf> {
    if let Ok(env_r) = env::var("EK_FS_ROOTS") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        let parts: Vec<String> = env_r.split(sep).map(String::from).collect();
        let found = clean_roots(&parts, false);
        if !found.is_empty() {
            return found;
        }
    }
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(env::temp_dir);
    let plugin_data = env::var("PLUGIN_DATA").ok().filter(|s| !s.is_empty());
    let mut cands = Vec::new();
    if let Ok(exp) = env::var("MCP_TOOL_HUB_CONFIG") {
        if !exp.is_empty() {
            let skip = plugin_data.as_ref().is_some_and(|pd| {
                exp == Path::new(pd).join("mcp-tool-hub-servers.json").to_string_lossy() && !Path::new(&exp).exists()
            });
            if !skip {
                cands.push(PathBuf::from(exp));
            }
        }
    }
    cands.push(home.join(".gemini/mcp-tool-hub-servers.json"));
    cands.push(home.join(".claude/mcp-tool-hub-servers.json"));

    for cfg_path in cands {
        let Ok(raw) = fs::read_to_string(&cfg_path) else { continue };
        let Ok(data) = serde_json::from_str::<Value>(&raw) else { continue };
        if let Some(arr) = data.get("filesystemRoots").and_then(Value::as_array) {
            let strs: Vec<String> = arr.iter().filter_map(Value::as_str).map(String::from).collect();
            let found = clean_roots(&strs, false);
            if !found.is_empty() { return found; }
        }
        if let Some(fs_cfg) = data.get("mcpServers").and_then(|m| m.get("filesystem")) {
            for (key, skip) in [("roots", false), ("args", true)] {
                if let Some(arr) = fs_cfg.get(key).and_then(Value::as_array) {
                    let strs: Vec<String> = arr.iter().filter_map(Value::as_str).map(String::from).collect();
                    let found = clean_roots(&strs, skip);
                    if !found.is_empty() { return found; }
                }
            }
        }
    }
    Vec::new()
}
