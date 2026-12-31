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

/// A file filter as ripgrep reads it: `*`, `?`, `**` as a whole folder part, `{a,b}`, `[!a]`, `\[`, and `!` in front to leave files out.
#[derive(Debug)]
pub struct Glob { rx: Regex, negated: bool, whole_path: bool }

impl Glob {
    pub fn new(pattern: &str) -> Result<Glob, String> {
        let (negated, body) = pattern.strip_prefix('!').map_or((false, pattern), |rest| (true, rest));
        let expr = glob_expr(body.strip_prefix('/').unwrap_or(body)).map_err(|why| format!("invalid glob '{pattern}': {why}"))?;
        let rx = Regex::new(&expr).map_err(|_| format!("invalid glob '{pattern}'"))?;
        Ok(Glob { rx, negated, whole_path: body.contains('/') })
    }

    /// `rel` is the path below the searched folder, with `/`; a filter without `/` looks at the file name only.
    pub fn allows(&self, rel: &str) -> bool {
        let part = if self.whole_path { rel } else { rel.rsplit('/').next().unwrap_or(rel) };
        self.rx.is_match(part) != self.negated
    }
}

fn glob_expr(pattern: &str) -> Result<String, &'static str> {
    let chars: Vec<char> = pattern.chars().collect();
    let (mut out, mut i, mut depth) = (String::from("(?s)^"), 0, 0usize);
    while i < chars.len() {
        let part_start = i == 0 || matches!(chars[i - 1], '/' | '{' | ',');
        match chars[i] {
            '\\' if i + 1 < chars.len() => { i += 1; out.push_str(&regex::escape(&chars[i].to_string())); }
            '*' if part_start && chars[i..].starts_with(&['*', '*', '/']) => { out.push_str("(?:.*/)?"); i += 2; }
            '*' if part_start && chars[i..].starts_with(&['*', '*']) && matches!(chars.get(i + 2), None | Some('}' | ',')) => { out.push_str(".*"); i += 1; }
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '{' => { depth += 1; out.push_str("(?:"); }
            ',' if depth > 0 => out.push('|'),
            '}' => { depth = depth.checked_sub(1).ok_or("'}' without '{'")?; out.push(')'); }
            '[' => i = push_class(&chars, i, &mut out)?,
            c => out.push_str(&regex::escape(&c.to_string())),
        }
        i += 1;
    }
    if depth > 0 { return Err("missing '}'"); }
    out.push('$');
    Ok(out)
}

/// Writes the character class that opens at `open`; returns the index of its `]`. A `]` right after the opening is a plain character.
fn push_class(chars: &[char], open: usize, out: &mut String) -> Result<usize, &'static str> {
    let negated = matches!(chars.get(open + 1), Some('!' | '^'));
    let first = open + 1 + usize::from(negated);
    let close = (first + 1..chars.len()).find(|&k| chars[k] == ']').ok_or("missing ']'")?;
    out.push_str(if negated { "[^/" } else { "[" });
    for (k, &c) in chars[first..close].iter().enumerate() {
        let range = c == '-' && k > 0 && first + k + 1 < close;
        if !range && !c.is_alphanumeric() && c.is_ascii() { out.push('\\'); }
        out.push(c);
    }
    out.push(']');
    Ok(close)
}

#[cfg(test)]
mod tests;
