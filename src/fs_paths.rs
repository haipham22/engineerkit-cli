use regex::Regex;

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

/// Generated or vendored directories that `ls -R`, `grep` and `replace` do not descend into.
pub const HEAVY_DIRS: &[&str] = &[
    "node_modules", "dist", "build", ".next", ".nuxt",
    "__pycache__", ".venv", "venv", "vendor", "target", ".git", "coverage",
];

/// `**` crosses `/` (`**/` also stands for no folder at all), `*` does not, `\[` is a plain `[`; everything else is literal.
pub fn glob_regex(pattern: &str) -> Option<Regex> {
    let chars: Vec<char> = pattern.chars().collect();
    let (mut out, mut i) = (String::from("^"), 0);
    while i < chars.len() {
        if chars[i] == '\\' && i + 1 < chars.len() {
            out.push_str(&regex::escape(&chars[i + 1].to_string()));
            i += 2;
        } else if chars[i..].starts_with(&['*', '*', '/']) {
            out.push_str("(?:.*/)?");
            i += 3;
        } else if i + 1 < chars.len() && chars[i] == '*' && chars[i + 1] == '*' {
            out.push_str(".*");
            i += 2;
        } else if chars[i] == '*' {
            out.push_str("[^/]*");
            i += 1;
        } else {
            out.push_str(&regex::escape(&chars[i].to_string()));
            i += 1;
        }
    }
    out.push('$');
    Regex::new(&out).ok()
}

#[cfg(test)]
mod tests;
