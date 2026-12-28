use regex::Regex;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const APPROVED_PREFIX: &str = "APPROVED:";

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = ((bytes[i + 1] as char).to_digit(16), (bytes[i + 2] as char).to_digit(16)) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn privacy_regexes() -> &'static [Regex] {
    static PATS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATS.get_or_init(|| {
        // Any case: macOS and Windows disks open .ENV as .env.
        [r"^\.env$", r"^\.env\.", r"\.env$", r"/\.env\.", r"credentials", r"secrets?\.(?:ya?ml|json|toml|txt|ini|properties)$", r"\.pem$", r"\.key$", r"id_rsa", r"id_ed25519"]
            .iter().map(|p| Regex::new(&format!("(?i){p}")).unwrap()).collect()
    })
}

fn is_safe_file(clean_path: &str) -> bool {
    let base = clean_path.rsplit('/').next().unwrap_or(clean_path).to_ascii_lowercase();
    base.ends_with(".example") || base.ends_with(".sample") || base.ends_with(".template")
}

pub fn has_approval_prefix(path: &str) -> bool { path.starts_with(APPROVED_PREFIX) }

pub fn is_privacy_sensitive(raw_path: &str) -> bool {
    if raw_path.is_empty() { return false; }
    let stripped = raw_path.strip_prefix(APPROVED_PREFIX).unwrap_or(raw_path).replace('\\', "/");
    let clean = percent_decode(&stripped);
    if is_safe_file(&clean) { return false; }
    let base = clean.rsplit('/').next().unwrap_or(&clean);
    privacy_regexes().iter().any(|rx| rx.is_match(base) || rx.is_match(&clean))
}

/// The file a path really opens, links followed, also when that file does not exist yet.
fn real_path(path: &str) -> PathBuf {
    let mut real = PathBuf::from(path);
    for _ in 0..40 {
        if let Ok(found) = real.canonicalize() { return found; }
        let Ok(target) = real.read_link() else { break };
        real = real.parent().unwrap_or(Path::new("")).join(target);
    }
    real
}

/// The sensitive name behind a path: its own, or that of the file its links lead to.
pub fn sensitive_target(raw_path: &str) -> Option<String> {
    if raw_path.is_empty() { return None; }
    if is_privacy_sensitive(raw_path) { return Some(raw_path.to_string()); }
    let real = real_path(raw_path.strip_prefix(APPROVED_PREFIX).unwrap_or(raw_path));
    // Folders above the project say nothing about the file, e.g. a project kept in `credentials-service/`.
    let cwd = std::env::current_dir().and_then(|d| d.canonicalize()).unwrap_or_default();
    let name = match real.strip_prefix(&cwd) {
        Ok(inside) => inside.to_path_buf(),
        Err(_) => { let parts: Vec<_> = real.components().rev().take(2).collect(); parts.into_iter().rev().collect() }
    };
    is_privacy_sensitive(&name.to_string_lossy()).then(|| real.to_string_lossy().into_owned())
}

/// One line naming the files a folder-wide search or replace left out, so that nothing is missed in silence.
pub fn left_out_note(names: &[String]) -> String {
    if names.is_empty() { return String::new(); }
    let more = if names.len() > 5 { format!(" and {} more", names.len() - 5) } else { String::new() };
    format!("\n(left out, may hold secrets: {}{more})", names[..names.len().min(5)].join(", "))
}

/// Files a folder-wide search or replace leaves out: sensitive ones, but not source code such as `credentials.ts`,
/// or a rename over the project would silently miss it.
pub fn is_left_out_of_walks(name: &str) -> bool {
    static SOURCE: OnceLock<Regex> = OnceLock::new();
    let source = SOURCE.get_or_init(|| Regex::new(r"(?i)^[^.].*\.(tsx?|jsx?|[mc][jt]s|pyi?|go|rs|java|kts?|rb|php|cs|swift|dart|scala|vue|svelte|astro|c|cc|cpp|h|hpp|css|scss|less)$").unwrap());
    is_privacy_sensitive(name) && !source.is_match(name)
}

#[cfg(test)]
mod tests;
