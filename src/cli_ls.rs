use crate::cli_output::{
    check_cli_privacy, condense_output, record_cli_metric, DEFAULT_MAX_OUT, TARGETED_MAX_OUT,
};
use crate::cli_style::{badge, consume_display_flag, fmt_bytes, fmt_path, paint, B_BLUE, DIM};
use crate::fs_paths::has_binary_ext;
use crate::privacy;
use crate::scout_match::DEFAULT_PATTERNS;
use regex::Regex;
use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, UNIX_EPOCH};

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

pub fn run_cli_ls(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let (mut dir, mut grep_pat, mut s_line, mut e_line, mut max_c) = (".".to_string(), None::<String>, None::<usize>, None::<usize>, None::<usize>);
    let (mut recursive, mut reverse, mut sort_by, mut i) = (false, false, SortBy::Name, 0usize);
    while i < args.len() {
        match args[i].as_str() {
            "-R" | "--recursive" => { recursive = true; i += 1; }
            "-r" | "--reverse" => { reverse = true; i += 1; }
            "--sort" if i + 1 < args.len() => {
                let Some(m) = parse_sort_mode(&args[i + 1]) else { eprintln!("error: invalid --sort '{}' (expected name|lines|size|mtime)", args[i + 1]); return 2; };
                sort_by = m; i += 2;
            }
            tok if tok.starts_with("--sort=") => {
                let val = &tok["--sort=".len()..];
                let Some(m) = parse_sort_mode(val) else { eprintln!("error: invalid --sort '{val}' (expected name|lines|size|mtime)"); return 2; };
                sort_by = m; i += 1;
            }
            "-g" | "--grep" if i + 1 < args.len() => { grep_pat = Some(args[i + 1].clone()); i += 2; }
            "-s" | "--start" | "--start-line" if i + 1 < args.len() => { s_line = args[i + 1].parse().ok(); i += 2; }
            "-e" | "--end" | "--end-line" if i + 1 < args.len() => { e_line = args[i + 1].parse().ok(); i += 2; }
            "--max" | "--max-chars" if i + 1 < args.len() => { max_c = args[i + 1].parse().ok(); i += 2; }
            tok if tok.starts_with('-') && !tok.starts_with("--") && tok.len() > 2 && tok[1..].chars().all(|c| matches!(c, 'R' | 'r')) => {
                for c in tok[1..].chars() { if c == 'R' { recursive = true; } else { reverse = true; } }
                i += 1;
            }
            tok if consume_display_flag(tok) => { i += 1; }
            "-h" | "--help" => { println!("Usage: ek ls [dir] [-R] [--sort name|lines|size|mtime] [-r] [-g <pattern>] [-s <start>] [-e <end>]"); return 0; }
            tok if !tok.starts_with('-') => { dir = tok.to_string(); i += 1; }
            _ => { i += 1; }
        }
    }
    let clean_dir = match check_cli_privacy(&dir) { Ok(p) => p, Err(msg) => { eprintln!("error: {msg}"); return 2; } };
    let base_path = Path::new(clean_dir);
    let mut items = Vec::new();
    if recursive {
        if !base_path.is_dir() { eprintln!("error: ls {clean_dir}: not a directory"); return 1; }
        collect_recursive(base_path, base_path, &mut items);
    } else {
        let rd = match fs::read_dir(base_path) { Ok(r) => r, Err(e) => { eprintln!("error: ls {clean_dir}: {e}"); return 1; } };
        for e in rd.filter_map(|x| x.ok()) {
            let meta = e.metadata().ok();
            items.push(LsEntry {
                is_dir: e.file_type().map(|t| t.is_dir()).unwrap_or(false),
                rel: e.file_name().to_string_lossy().into_owned(), full_path: e.path(),
                size: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                mtime: meta.as_ref().map(mtime_secs).unwrap_or(0), lines: None,
            });
        }
    }
    let raw_len: usize = items.iter().map(|e| e.rel.len() + 12).sum();
    if let Some(ref pat) = grep_pat {
        let Ok(rx) = Regex::new(pat) else { eprintln!("error: invalid regex '{pat}'"); return 1 };
        items.retain(|e| rx.is_match(&e.rel));
    }
    if sort_by == SortBy::Lines {
        for e in &mut items { if !e.is_dir { e.lines = count_file_lines(&e.full_path, &e.rel, e.size); } }
    }
    sort_entries(&mut items, sort_by, reverse);
    let entries: Vec<String> = items.iter().map(|e| render_entry(e, sort_by)).collect();
    let total = entries.len();
    let (lo, hi) = (s_line.unwrap_or(1).max(1) - 1, e_line.unwrap_or(total).min(total));
    let sliced = if lo < hi && lo < total { &entries[lo..hi] } else { &[][..] };
    let body = format!("{} {}  ({total} entries)\n{}", badge(B_BLUE, "📁", "LS"), fmt_path(clean_dir), sliced.join("\n"));
    let cap = max_c.unwrap_or(if s_line.is_some() || e_line.is_some() || grep_pat.is_some() { TARGETED_MAX_OUT } else { DEFAULT_MAX_OUT });
    let out = condense_output(&body, cap, None);
    record_cli_metric("list_directory", raw_len, out.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{out}");
    0
}
