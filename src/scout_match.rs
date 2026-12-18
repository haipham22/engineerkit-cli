use regex::Regex;
use std::fs;
use std::path::{Path, PathBuf};

pub const DEFAULT_PATTERNS: &[&str] = &[
    "node_modules", "dist", "build", ".next", ".nuxt",
    "__pycache__", ".venv", "venv", "vendor", "target", ".git", "coverage",
];

/// Strips a leading `**/` and trailing `/**`, returning (regex prefix, core glob, regex suffix).
fn split_glob_affixes(pat: &str) -> (&'static str, &str, &'static str) {
    let (prefix, pat) = match pat.strip_prefix("**/") {
        Some(rest) => ("(?:.*/)?", rest),
        None => ("", pat),
    };
    let (pat, suffix) = match pat.strip_suffix("/**") {
        Some(rest) => (rest, "(?:/.*)?"),
        None => (pat, ""),
    };
    (prefix, pat, suffix)
}

/// Translates glob wildcards (`**`, `*`, `?`) into regex, escaping everything else.
fn push_glob_body(out: &mut String, pat: &str) {
    let chars: Vec<char> = pat.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        i = match chars[i] {
            '*' if chars.get(i + 1) == Some(&'*') => {
                out.push_str(".*");
                if chars.get(i + 2) == Some(&'/') { i + 3 } else { i + 2 }
            }
            '*' => { out.push_str("[^/]*"); i + 1 }
            '?' => { out.push_str("[^/]"); i + 1 }
            ch => { out.push_str(&regex::escape(&ch.to_string())); i + 1 }
        };
    }
}

fn glob_to_regex(raw: &str) -> Option<(bool, Regex)> {
    let negated = raw.starts_with('!');
    let (prefix, pat, suffix) = split_glob_affixes(if negated { &raw[1..] } else { raw });
    let mut out = String::from("^(?:");
    out.push_str(prefix);
    push_glob_body(&mut out, pat);
    out.push_str(suffix);
    out.push_str(")$");
    Regex::new(&out).ok().map(|rx| (negated, rx))
}

fn variants_for(p: &str) -> Vec<String> {
    if let Some(inner) = p.strip_prefix('!') {
        if inner.contains('/') || inner.contains('*') {
            return vec![p.to_string()];
        }
        return vec![format!("!**/{inner}"), format!("!**/{inner}/**")];
    }
    if p.contains('/') || p.contains('*') {
        return vec![p.to_string()];
    }
    vec![format!("**/{p}"), format!("**/{p}/**"), p.to_string(), format!("{p}/**")]
}

pub struct CompiledRule {
    rx: Regex,
    negated: bool,
    original: String,
}

pub fn compile_patterns(patterns: &[String]) -> Vec<CompiledRule> {
    let mut out = Vec::new();
    for p in patterns {
        for variant in variants_for(p) {
            if let Some((negated, rx)) = glob_to_regex(&variant) {
                out.push(CompiledRule { rx, negated, original: p.clone() });
            }
        }
    }
    out
}

pub fn match_path(compiled: &[CompiledRule], test_path: &str) -> Option<String> {
    let mut norm = test_path.replace('\\', "/");
    norm = norm.trim().to_string();
    loop {
        if let Some(r) = norm.strip_prefix("./") { norm = r.to_string(); }
        else if let Some(r) = norm.strip_prefix('/') { norm = r.to_string(); }
        else if let Some(r) = norm.strip_prefix("../") { norm = r.to_string(); }
        else { break; }
    }
    if norm.is_empty() {
        return None;
    }
    let mut blocked = false;
    let mut matched: Option<&str> = None;
    for rule in compiled {
        if rule.rx.is_match(&norm) {
            blocked = !rule.negated;
            matched = Some(&rule.original);
        }
    }
    if blocked { matched.map(String::from) } else { None }
}

fn read_patterns_file(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .ok()
        .map(|s| {
            s.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with('#'))
                .map(String::from)
                .collect()
        })
        .unwrap_or_default()
}

pub fn find_project_ekignore(start_dir: &Path) -> Option<PathBuf> {
    let mut cur = start_dir.to_path_buf();
    let git_root = loop {
        if cur.join(".git").exists() {
            break Some(cur);
        }
        if !cur.pop() {
            break None;
        }
    }?;
    for dotdir in [".claude", ".agents"] {
        let cand = git_root.join(dotdir).join(".ekignore");
        if cand.exists() {
            return Some(cand);
        }
    }
    None
}

pub fn load_patterns(plugin_root: &Path, cwd: &Path) -> Vec<String> {
    let global_path = plugin_root.join(".ekignore");
    let mut base = read_patterns_file(&global_path);
    if base.is_empty() {
        base = DEFAULT_PATTERNS.iter().map(|s| (*s).to_string()).collect();
    }
    if let Some(proj) = find_project_ekignore(cwd) {
        let same = fs::canonicalize(&proj).ok() == fs::canonicalize(&global_path).ok() && global_path.exists();
        if !same {
            base.extend(read_patterns_file(&proj));
        }
    }
    base
}

#[cfg(test)]
mod tests;
