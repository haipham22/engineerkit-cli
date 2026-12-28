use regex::Regex;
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
        [r"^\.env$", r"^\.env\.", r"\.env$", r"/\.env\.", r"(?i)credentials", r"(?i)secrets?\.ya?ml$", r"\.pem$", r"\.key$", r"id_rsa", r"id_ed25519"]
            .iter().map(|p| Regex::new(p).unwrap()).collect()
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

/// Files a folder-wide search or replace leaves out: sensitive ones, but not source code such as `credentials.ts`,
/// or a rename over the project would silently miss it.
pub fn is_left_out_of_walks(name: &str) -> bool {
    static SOURCE: OnceLock<Regex> = OnceLock::new();
    let source = SOURCE.get_or_init(|| Regex::new(r"(?i)^[^.].*\.(tsx?|jsx?|[mc][jt]s|pyi?|go|rs|java|kts?|rb|php|cs|swift|dart|scala|vue|svelte|astro|c|cc|cpp|h|hpp|css|scss|less)$").unwrap());
    is_privacy_sensitive(name) && !source.is_match(name)
}

#[cfg(test)]
mod tests;
