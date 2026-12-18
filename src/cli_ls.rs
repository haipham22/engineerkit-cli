use crate::cli_output::{
    check_cli_privacy, condense_output, record_cli_metric, DEFAULT_MAX_OUT, TARGETED_MAX_OUT,
};
use crate::cli_style::{badge, fmt_bytes, fmt_path, paint, B_BLUE, DIM};
use crate::fs_paths::has_binary_ext;
use crate::privacy;
use crate::scout_match::DEFAULT_PATTERNS;
use regex::Regex;
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

mod args;
use args::parse_ls_args;

const MAX_LINE_COUNT_BYTES: u64 = 4 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq)]
enum SortBy { Name, Lines, Size, Mtime }

struct LsEntry { is_dir: bool, rel: String, full_path: PathBuf, size: u64, mtime: i64, lines: Option<usize> }

fn parse_sort_mode(s: &str) -> Option<SortBy> {
    match s.to_ascii_lowercase().as_str() {
        "name" => Some(SortBy::Name),
        "lines" | "line" => Some(SortBy::Lines),
        "size" | "bytes" => Some(SortBy::Size),
        "mtime" | "time" | "modified" => Some(SortBy::Mtime),
        _ => None,
    }
}

fn mtime_secs(meta: &fs::Metadata) -> i64 {
    meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs() as i64).unwrap_or(0)
}

fn fmt_utc_minute(secs: i64) -> String {
    let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    let (hh, mm, z) = (rem / 3600, (rem % 3600) / 60, days + 719_468);
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let yr = yoe as i64 + era * 400 + i64::from(m <= 2);
    format!("{yr:04}-{m:02}-{d:02} {hh:02}:{mm:02}")
}

fn count_file_lines(path: &Path, rel: &str, size: u64) -> Option<usize> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    if size > MAX_LINE_COUNT_BYTES || has_binary_ext(name) || privacy::is_privacy_sensitive(rel) || privacy::is_privacy_sensitive(name) {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    if bytes.iter().take(512).any(|&b| b == 0) { return None; }
    if bytes.is_empty() { return Some(0); }
    Some(bytes.iter().filter(|&&b| b == b'\n').count() + usize::from(bytes.last() != Some(&b'\n')))
}

fn collect_recursive(base: &Path, cur: &Path, out: &mut Vec<LsEntry>) {
    let Ok(rd) = fs::read_dir(cur) else { return };
    for entry in rd.filter_map(|e| e.ok()) {
        let p = entry.path();
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_dir() {
            if !DEFAULT_PATTERNS.contains(&name) { collect_recursive(base, &p, out); }
        } else if ft.is_file() {
            let meta = entry.metadata().ok();
            let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy().replace('\\', "/");
            out.push(LsEntry {
                is_dir: false, rel, full_path: p,
                size: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                mtime: meta.as_ref().map(mtime_secs).unwrap_or(0), lines: None,
            });
        }
    }
}

fn sort_entries(items: &mut [LsEntry], mode: SortBy, reverse: bool) {
    items.sort_by(|a, b| {
        let ord = match mode {
            SortBy::Name => {
                let grp = b.is_dir.cmp(&a.is_dir);
                if grp != Ordering::Equal { return grp; }
                a.rel.cmp(&b.rel)
            }
            SortBy::Lines => {
                let grp = a.is_dir.cmp(&b.is_dir);
                if grp != Ordering::Equal { return grp; }
                a.lines.unwrap_or(0).cmp(&b.lines.unwrap_or(0))
            }
            SortBy::Size => { let grp = a.is_dir.cmp(&b.is_dir); if grp != Ordering::Equal { return grp; } a.size.cmp(&b.size) }
            SortBy::Mtime => a.mtime.cmp(&b.mtime),
        };
        (if reverse { ord.reverse() } else { ord }).then_with(|| a.rel.cmp(&b.rel))
    });
}

fn render_entry(e: &LsEntry, mode: SortBy) -> String {
    if e.is_dir {
        let base = format!("{} {}", paint(B_BLUE, "[DIR] "), paint(B_BLUE, &format!("{}/", e.rel)));
        return if mode == SortBy::Mtime { format!("{base}  {}", paint(DIM, &format!("({})", fmt_utc_minute(e.mtime)))) } else { base };
    }
    let base = format!("{} {}", paint(DIM, "[FILE]"), e.rel);
    match mode {
        SortBy::Name => base,
        SortBy::Lines => {
            let m = match e.lines { Some(n) => format!("({n}L, {})", fmt_bytes(e.size as usize)), None => format!("(bin, {})", fmt_bytes(e.size as usize)) };
            format!("{base}  {}", paint(DIM, &m))
        }
        SortBy::Size => format!("{base}  {}", paint(DIM, &format!("({})", fmt_bytes(e.size as usize)))),
        SortBy::Mtime => format!("{base}  {}", paint(DIM, &format!("({}, {})", fmt_utc_minute(e.mtime), fmt_bytes(e.size as usize)))),
    }
}

fn collect_flat(base_path: &Path, clean_dir: &str) -> Result<Vec<LsEntry>, i32> {
    let rd = fs::read_dir(base_path).map_err(|e| { eprintln!("error: ls {clean_dir}: {e}"); 1 })?;
    Ok(rd.filter_map(|x| x.ok()).map(|e| {
        let meta = e.metadata().ok();
        LsEntry {
            is_dir: e.file_type().map(|t| t.is_dir()).unwrap_or(false),
            rel: e.file_name().to_string_lossy().into_owned(), full_path: e.path(),
            size: meta.as_ref().map(|m| m.len()).unwrap_or(0),
            mtime: meta.as_ref().map(mtime_secs).unwrap_or(0), lines: None,
        }
    }).collect())
}

fn collect_items(base_path: &Path, clean_dir: &str, recursive: bool) -> Result<Vec<LsEntry>, i32> {
    if !recursive { return collect_flat(base_path, clean_dir); }
    if !base_path.is_dir() { eprintln!("error: ls {clean_dir}: not a directory"); return Err(1); }
    let mut items = Vec::new();
    collect_recursive(base_path, base_path, &mut items);
    Ok(items)
}

pub fn run_cli_ls(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let o = match parse_ls_args(args) { Ok(o) => o, Err(code) => return code };
    let clean_dir = match check_cli_privacy(&o.dir) { Ok(p) => p, Err(msg) => { eprintln!("error: {msg}"); return 2; } };
    let base_path = Path::new(clean_dir);
    let mut items = match collect_items(base_path, clean_dir, o.recursive) { Ok(v) => v, Err(code) => return code };
    let raw_len: usize = items.iter().map(|e| e.rel.len() + 12).sum();
    if let Some(ref pat) = o.grep_pat {
        let Ok(rx) = Regex::new(pat) else { eprintln!("error: invalid regex '{pat}'"); return 1 };
        items.retain(|e| rx.is_match(&e.rel));
    }
    if o.sort_by == SortBy::Lines {
        for e in items.iter_mut().filter(|e| !e.is_dir) { e.lines = count_file_lines(&e.full_path, &e.rel, e.size); }
    }
    sort_entries(&mut items, o.sort_by, o.reverse);
    let entries: Vec<String> = items.iter().map(|e| render_entry(e, o.sort_by)).collect();
    let total = entries.len();
    let (lo, hi) = (o.s_line.unwrap_or(1).max(1) - 1, o.e_line.unwrap_or(total).min(total));
    let sliced = if lo < hi && lo < total { &entries[lo..hi] } else { &[][..] };
    let body = format!("{} {}  ({total} entries)\n{}", badge(B_BLUE, "📁", "LS"), fmt_path(clean_dir), sliced.join("\n"));
    let targeted = o.s_line.is_some() || o.e_line.is_some() || o.grep_pat.is_some();
    let cap = o.max_c.unwrap_or(if targeted { TARGETED_MAX_OUT } else { DEFAULT_MAX_OUT });
    let out = condense_output(&body, cap, None);
    record_cli_metric("list_directory", raw_len, out.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{out}");
    0
}
