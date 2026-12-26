use super::{nudge_message, rx};
use crate::write_helpers::{path_matches, rel_inside_project, walk_files_rec};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

fn str_vec(cfg: &Value, k: &str) -> Vec<String> {
    cfg.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default()
}

fn rel_str(p: &Path, root: &Path) -> Option<String> {
    p.strip_prefix(root).ok().map(|r| r.to_string_lossy().replace('\\', "/"))
}

/// (project-relative path, screens-map config) when a new UI file is under gallery-first law.
fn ui_target(root: &Path, tool_name: &str, file_path: &str) -> Option<(String, Value)> {
    if tool_name != "Write" || file_path.is_empty() || Path::new(file_path).exists() { return None; }
    let rel = rel_inside_project(root, file_path)?;
    if rel.starts_with("prototype/") || rel.ends_with(".md") { return None; }
    let raw = fs::read_to_string(root.join("prototype/screens-map.json")).ok()?;
    let cfg = serde_json::from_str::<Value>(&raw).ok()?;
    let ui_dirs = str_vec(&cfg, "uiDirs");
    if ui_dirs.is_empty() || path_matches(&str_vec(&cfg, "waive"), &rel) || !path_matches(&ui_dirs, &rel) { return None; }
    Some((rel, cfg))
}

fn gallery_dirs(cfg: &Value, root: &Path) -> Vec<PathBuf> {
    ["galleryScreens", "galleryEmails"].iter()
        .filter_map(|k| cfg.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(|d| root.join(d))).collect()
}

fn find_screen(g_dirs: &[PathBuf], stem: &str, root: &Path) -> Option<String> {
    let mut files = Vec::new();
    for d in g_dirs { if d.is_dir() { walk_files_rec(d, &mut files); } }
    let s_id_re = &rx().2;
    let file_stem = |p: &PathBuf| p.file_stem().and_then(|x| x.to_str()).map(str::to_owned);
    let by_stem = files.iter().find(|p| {
        let s = file_stem(p).unwrap_or_default();
        !s.is_empty() && !stem.is_empty() && (s.contains(stem) || stem.contains(s.as_str()))
    }).and_then(|p| rel_str(p, root));
    by_stem.or_else(|| {
        files.iter().find(|p| file_stem(p).is_some_and(|s| s_id_re.is_match(&s))).and_then(|p| rel_str(p, root))
    })
}

fn missing_screen_error(rel: &str, stem: &str, g_dirs: &[PathBuf], root: &Path) -> String {
    let existing_hints: Vec<String> = g_dirs.iter().filter(|d| d.is_dir()).filter_map(|d| rel_str(d, root)).collect();
    let hint = if existing_hints.is_empty() { "prototype/gallery".to_string() } else { existing_hints.join(" or ") };
    format!(
        "prototype guard: blocked - new UI needs a gallery screen first\n  {rel} is new UI source but no gallery screen matches '{stem}'\n  in {hint}.\n  create the screen in the gallery first, or add a waive pattern\n  for this path in prototype/screens-map.json\n"
    )
}

pub(super) fn new_ui_needs_screen(root: &Path, tool_name: &str, file_path: &str) -> Result<Option<String>, String> {
    let Some((rel, cfg)) = ui_target(root, tool_name, file_path) else { return Ok(None) };
    let stem = Path::new(file_path).file_stem().and_then(|s| s.to_str()).unwrap_or("");
    let g_dirs = gallery_dirs(&cfg, root);
    let Some(m) = find_screen(&g_dirs, stem, root) else {
        return Err(missing_screen_error(&rel, stem, &g_dirs, root));
    };
    if require_approval(&cfg) {
        if let Some(state) = unapproved_state(root) {
            return Err(format!(
                "prototype guard: blocked - prototype not approved yet\n  a gallery screen exists for {rel}, but prototype/APPROVED.md is {state}.\n  present the gallery to the user and ask them to approve the direction\n  (user-owned decision: ask, don't decide); the sheet is scaffolded\n  with Status: PENDING — flip it to Status: APPROVED (screen ids + date)\n  only after the user signs off, then write UI code\n"
            ));
        }
    }
    Ok(Some(nudge_message(&m)))
}

/// Declaring `uiDirs` arms the approval gate; an explicit `requireApproval: false` opts out.
fn require_approval(cfg: &Value) -> bool {
    cfg.get("requireApproval").and_then(Value::as_bool).unwrap_or(true)
}

/// `Some("missing" | "pending")` while the sheet is absent or its first Status line says anything but APPROVED; a sheet without a Status line counts as approved.
fn unapproved_state(root: &Path) -> Option<&'static str> {
    let Ok(text) = fs::read_to_string(root.join("prototype/APPROVED.md")) else { return Some("missing") };
    let status = text.lines().find_map(status_word)?;
    if status.eq_ignore_ascii_case("approved") { None } else { Some("pending") }
}

/// The word after `Status:`, seen through Markdown decoration (`**Status:**`, `- Status:`) so it cannot hide the line.
fn status_word(line: &str) -> Option<&str> {
    let decor = |c: char| " \t*_`".contains(c);
    let rest = line.trim_start_matches(|c: char| " \t>*_`#-".contains(c));
    if !rest.get(..6)?.eq_ignore_ascii_case("status") { return None; }
    let value = rest[6..].trim_start_matches(decor).strip_prefix(':')?.trim_start_matches(decor);
    Some(&value[..value.find(|c: char| !c.is_ascii_alphabetic()).unwrap_or(value.len())])
}

#[cfg(test)]
mod tests;
