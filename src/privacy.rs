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
        [r"^\.env$", r"^\.env\.", r"\.env$", r"/\.env\.", r"credentials", r"secrets?\.(?:[\w-]+\.)*(?:ya?ml|json|toml|txt|ini|properties|conf|cfg|xml|tf|tfvars|bak|old|orig|backup)$", r"(?:^|/)secrets?\.(?:[\w-]+\.)*(?:sh|sql|csv|config|jsonc|hcl)$", r"(?:^|/)secrets?\.d/", r"\.pem$", r"\.key$", r"id_rsa", r"id_ed25519", r"(?:^|[^a-z0-9])id_(?:ec)?dsa"]
            .iter().map(|p| Regex::new(&format!("(?i){p}")).unwrap()).collect()
    })
}

fn is_safe_file(clean_path: &str) -> bool {
    let base = clean_path.rsplit('/').next().unwrap_or(clean_path).to_ascii_lowercase();
    static INNER: OnceLock<Regex> = OnceLock::new();
    base.ends_with(".example") || base.ends_with(".sample") || base.ends_with(".template")
        || INNER.get_or_init(|| Regex::new(r"(?:credentials|secrets?)\.(?:[\w-]+\.)*(?:example|sample|template|schema|i18n)\.(?:ya?ml|json|toml|txt|ini|properties|conf|cfg|xml|tf|tfvars|sh|sql|csv|config|jsonc|hcl)$").unwrap()).is_match(&base)
}

/// A guide about credentials is prose; a file called just `credentials.md` may hold them. The kit's hook exempts the same names.
fn is_credentials_doc(base: &str) -> bool {
    let low = base.to_ascii_lowercase();
    low.contains("credentials") && !low.trim_start_matches('.').starts_with("credentials.")
        && [".md", ".mdx", ".rst", ".adoc", ".html"].iter().any(|e| low.ends_with(e))
}

/// `APPROVED: minutes.md`, with a space, is the name of a file and no approval.
pub fn has_approval_prefix(path: &str) -> bool { path.strip_prefix(APPROVED_PREFIX).is_some_and(|rest| !rest.starts_with(' ')) }

fn without_approval(path: &str) -> &str { if has_approval_prefix(path) { &path[APPROVED_PREFIX.len()..] } else { path } }

pub fn is_privacy_sensitive(raw_path: &str) -> bool {
    if raw_path.is_empty() { return false; }
    let stripped = without_approval(raw_path).replace('\\', "/");
    let clean = percent_decode(&stripped);
    if is_safe_file(&clean) { return false; }
    let base = clean.rsplit('/').next().unwrap_or(&clean);
    if is_credentials_doc(base) {
        static WORD: OnceLock<Regex> = OnceLock::new();
        return is_privacy_sensitive(&WORD.get_or_init(|| Regex::new("(?i)credentials").unwrap()).replace_all(&clean, ""));
    }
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

fn repo_of(path: &Path) -> Option<&Path> { path.ancestors().find(|dir| dir.join(".git").exists()) }

/// The part of a full path that says something about the file: folders above the repository it shares with the working
/// folder, above the working folder or above its own repository do not, so a project kept in `credentials-service/` is no secret.
fn telling_part(full: &Path) -> String {
    let cwd = std::env::current_dir().and_then(|d| d.canonicalize()).unwrap_or_default();
    let repo = repo_of(full);
    let home = repo.filter(|r| Some(*r) == repo_of(&cwd)).unwrap_or(&cwd);
    full.strip_prefix(home).ok().or_else(|| full.strip_prefix(repo?).ok()).unwrap_or(full).to_string_lossy().into_owned()
}

/// The sensitive name behind a path: its own, or that of the file its links lead to.
pub fn sensitive_target(raw_path: &str) -> Option<String> {
    if raw_path.is_empty() { return None; }
    let plain = Path::new(without_approval(raw_path));
    let outside = plain.is_absolute() || plain.components().any(|c| c == std::path::Component::ParentDir);
    let own = match (outside, plain.parent(), plain.file_name()) {
        (true, Some(dir), Some(name)) => telling_part(&real_path(&dir.to_string_lossy()).join(name)),
        _ => raw_path.to_string(),
    };
    if is_privacy_sensitive(&own) { return Some(raw_path.to_string()); }
    let real = real_path(&plain.to_string_lossy());
    is_privacy_sensitive(&telling_part(&real)).then(|| real.to_string_lossy().into_owned())
}

/// One line naming the files a folder-wide search or replace left out, so that nothing is missed in silence.
pub fn left_out_note(names: &[String]) -> String {
    if names.is_empty() { return String::new(); }
    let more = if names.len() > 5 { format!(" and {} more", names.len() - 5) } else { String::new() };
    format!("\n(left out, may hold secrets: {}{more})", names[..names.len().min(5)].join(", "))
}

/// Files a folder-wide search or replace leaves out: sensitive ones, but not source code such as `credentials.ts`,
/// or a rename over the project would silently miss it. `rel` is the path below the searched folder.
pub fn is_left_out_of_walks(rel: &str) -> bool {
    static SOURCE: OnceLock<Regex> = OnceLock::new();
    let source = SOURCE.get_or_init(|| Regex::new(r"(?i)^[^.].*\.(tsx?|jsx?|[mc][jt]s|pyi?|go|rs|java|kts?|rb|php|cs|swift|dart|scala|vue|svelte|astro|c|cc|cpp|h|hpp|css|scss|less)$").unwrap());
    is_privacy_sensitive(rel) && !source.is_match(rel.rsplit('/').next().unwrap_or(rel))
}

#[cfg(test)]
mod tests;
