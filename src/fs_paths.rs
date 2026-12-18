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
        home_dir().join(rest)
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
        return home_dir().join(rest);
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

fn home_dir() -> PathBuf {
    env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(env::temp_dir)
}

fn non_empty_roots(found: Vec<PathBuf>) -> Option<Vec<PathBuf>> {
    (!found.is_empty()).then_some(found)
}

fn env_roots() -> Option<Vec<PathBuf>> {
    let env_r = env::var("EK_FS_ROOTS").ok()?;
    let sep = if cfg!(windows) { ';' } else { ':' };
    let parts: Vec<String> = env_r.split(sep).map(String::from).collect();
    non_empty_roots(clean_roots(&parts, false))
}

fn hub_config_override() -> Option<PathBuf> {
    let plugin_data = env::var("PLUGIN_DATA").ok().filter(|s| !s.is_empty());
    let exp = env::var("MCP_TOOL_HUB_CONFIG").ok().filter(|s| !s.is_empty())?;
    let skip = plugin_data.as_ref().is_some_and(|pd| {
        exp == Path::new(pd).join("mcp-tool-hub-servers.json").to_string_lossy() && !Path::new(&exp).exists()
    });
    (!skip).then(|| PathBuf::from(exp))
}

fn roots_from_array(v: Option<&Value>, skip_flags: bool) -> Option<Vec<PathBuf>> {
    let strs: Vec<String> = v?.as_array()?.iter().filter_map(Value::as_str).map(String::from).collect();
    non_empty_roots(clean_roots(&strs, skip_flags))
}

fn roots_from_config(data: &Value) -> Option<Vec<PathBuf>> {
    roots_from_array(data.get("filesystemRoots"), false).or_else(|| {
        let fs_cfg = data.get("mcpServers").and_then(|m| m.get("filesystem"))?;
        roots_from_array(fs_cfg.get("roots"), false).or_else(|| roots_from_array(fs_cfg.get("args"), true))
    })
}

fn roots_from_config_file(cfg_path: &Path) -> Option<Vec<PathBuf>> {
    let raw = fs::read_to_string(cfg_path).ok()?;
    let data = serde_json::from_str::<Value>(&raw).ok()?;
    roots_from_config(&data)
}

pub fn discover_filesystem_roots() -> Vec<PathBuf> {
    if let Some(found) = env_roots() {
        return found;
    }
    let home = home_dir();
    let mut cands = hub_config_override().into_iter()
        .chain([home.join(".gemini/mcp-tool-hub-servers.json"), home.join(".claude/mcp-tool-hub-servers.json")]);
    cands.find_map(|p| roots_from_config_file(&p)).unwrap_or_default()
}

#[cfg(test)]
mod tests;
