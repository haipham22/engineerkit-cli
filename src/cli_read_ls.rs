use crate::cli_output::{
    check_cli_privacy, condense_output, extract_outline, record_cli_metric, select_json_path,
    DEFAULT_MAX_OUT, RAW_MAX_OUT, TARGETED_MAX_OUT,
};
use crate::cli_style::{badge, fmt_path, gutter, paint, use_color, B_BLUE, B_YELLOW, DIM, GREEN};
use crate::fs_paths::is_archive_path;
use crate::symbol_scope::find_defs;
use regex::Regex;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

mod args;
use args::{parse_read_args, ReadOpts};

type Slice = (Option<usize>, Option<usize>);

/// Parses an inline `:N`, `:A-B`, `:A.B`, `:-N` (tail) or `:N-` range; returns (start, end, tail).
fn parse_inline_range(range: &str) -> Option<(Option<usize>, Option<usize>, Option<usize>)> {
    let positive = |s: &str| s.parse::<usize>().ok().filter(|&n| n > 0);
    if let Some(t) = range.strip_prefix('-') { return positive(t).map(|t| (None, None, Some(t))); }
    if let Some(s) = range.strip_suffix('-').and_then(positive) { return Some((Some(s), None, None)); }
    if !range.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | '.')) { return None; }
    let p: Vec<usize> = range.split(['-', '.']).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
    match p.as_slice() {
        [a] => Some((Some(*a), Some(*a + 80), None)),
        [a, b] => Some((Some(*a), Some(*b), None)),
        _ => None,
    }
}

fn parse_file_slice(arg: &str) -> (String, Option<usize>, Option<usize>, Option<usize>) {
    if Path::new(arg).exists() { return (arg.to_string(), None, None, None); }
    let parsed = arg.rsplit_once(':')
        .filter(|(base, range)| !base.is_empty() && !range.is_empty())
        .and_then(|(base, range)| parse_inline_range(range).map(|r| (base, r)));
    match parsed {
        Some((base, (s, e, t))) => (base.to_string(), s, e, t),
        None => (arg.to_string(), None, None, None),
    }
}

fn read_archive_text(path: &str, entry: Option<&str>) -> Result<String, String> {
    let low = path.to_lowercase();
    let is_zip = low.ends_with(".zip") || low.ends_with(".whl") || low.ends_with(".jar");
    let primary = match (is_zip, entry) {
        (true, None) => Command::new("unzip").args(["-Z1", path]).output(),
        (true, Some(m)) => Command::new("unzip").args(["-p", path, m]).output(),
        (false, None) => Command::new("tar").args(["-tf", path]).output(),
        (false, Some(m)) => Command::new("tar").args(["-xOf", path, m]).output(),
    };
    let out = match primary {
        Ok(o) => o,
        Err(_) if is_zip => match entry {
            None => Command::new("tar").args(["-tf", path]).output(),
            Some(m) => Command::new("tar").args(["-xOf", path, m]).output(),
        }.map_err(|e| format!("archive tool failed: {e}"))?,
        Err(e) => return Err(format!("archive tool failed: {e}")),
    };
    if !out.status.success() { return Err(String::from_utf8_lossy(&out.stderr).trim().to_string()); }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn mark_context(lines: &[&str], rx: &Regex, ctx: usize) -> (Vec<bool>, usize) {
    let (mut keep, mut matches) = (vec![false; lines.len()], 0usize);
    for idx in lines.iter().enumerate().filter(|(_, l)| rx.is_match(l)).map(|(idx, _)| idx) {
        matches += 1;
        for flag in &mut keep[idx.saturating_sub(ctx)..(idx + ctx + 1).min(lines.len())] { *flag = true; }
    }
    (keep, matches)
}

fn filter_in_file_grep(raw: &str, fpath: &str, pat: &str, ctx: usize) -> Result<String, String> {
    let rx = Regex::new(pat).map_err(|e| format!("invalid regex '{pat}': {e}"))?;
    let lines: Vec<&str> = raw.lines().collect();
    let (keep, matches) = mark_context(&lines, &rx, ctx);
    let hdr = format!("{} {}  (grep /{pat}/: {} of {} lines matched)", badge(B_BLUE, "📖", "READ"), fmt_path(fpath), paint(GREEN, &matches.to_string()), lines.len());
    if matches == 0 { return Ok(hdr); }
    let (mut out, mut prev) = (Vec::new(), None::<usize>);
    for idx in keep.iter().enumerate().filter(|(_, &k)| k).map(|(idx, _)| idx) {
        if prev.is_some_and(|p| idx > p + 1) { out.push(if use_color() { paint(DIM, "   ──") } else { "---".to_string() }); }
        let body = if use_color() { rx.replace_all(lines[idx], |caps: &regex::Captures| paint(B_YELLOW, &caps[0])).into_owned() } else { lines[idx].to_string() };
        out.push(format!("{} {body}", gutter(idx + 1, 5)));
        prev = Some(idx);
    }
    Ok(format!("{hdr}\n{}", out.join("\n")))
}

/// Explicit start/end win; otherwise a tail count maps to the last N lines.
fn effective_range(explicit: Slice, tail: Option<usize>, n: usize) -> Slice {
    if explicit.0.is_some() || explicit.1.is_some() { return explicit; }
    match tail {
        Some(tn) => (Some(n.saturating_sub(tn).saturating_add(1).max(1)), Some(n)),
        None => (None, None),
    }
}

fn render_line_range(hdr: &str, p_disp: &str, all: &[&str], (s, e): Slice, cap: usize) -> String {
    if all.is_empty() { return format!("{hdr} {p_disp}  (0 lines)"); }
    let (lo, hi) = (s.unwrap_or(1).max(1), e.unwrap_or(all.len()).min(all.len()));
    if lo > all.len() || lo > hi {
        return format!("{hdr} {p_disp}  (lines {lo}..{hi} out of range, total {} lines)", all.len());
    }
    let body: Vec<String> = (lo..=hi).map(|n| format!("{} {}", gutter(n, 4), all[n - 1])).collect();
    format!("{hdr} {p_disp}  (lines {lo}..{hi} of {})\n{}", all.len(), condense_output(&body.join("\n"), cap, Some((lo, all.len()))))
}

fn grep_block(content: &str, all: &[&str], fpath: &str, gp: &str, o: &ReadOpts, (s, e): Slice) -> Result<String, i32> {
    let src = if s.is_some() || e.is_some() {
        let lo = s.unwrap_or(1).max(1).saturating_sub(1).min(all.len());
        let hi = e.unwrap_or(all.len()).min(all.len()).max(lo);
        all[lo..hi].join("\n")
    } else { content.to_string() };
    filter_in_file_grep(&src, fpath, gp, o.ctx).map_err(|e| { eprintln!("error: {e}"); 1 })
}

/// Each block is cut on its own, once, so that its notice counts lines of the file and its saved copy is whole.
fn render_block(content: &str, fpath: &str, o: &ReadOpts, eff: Slice, cap: usize) -> Result<String, i32> {
    if let Some(ref jp) = o.jpath {
        return select_json_path(content, jp).map(|v| condense_output(&v, cap, None)).map_err(|e| { eprintln!("error: {fpath}: {e}"); 1 });
    }
    if o.outline { return Ok(condense_output(&extract_outline(content, fpath), cap, None)); }
    let all: Vec<&str> = content.lines().collect();
    if let Some(ref gp) = o.grep_pat { return grep_block(content, &all, fpath, gp, o, eff).map(|v| condense_output(&v, cap, None)); }
    let (hdr, p_disp) = (badge(B_BLUE, "📖", "READ"), fmt_path(fpath));
    if eff.0.is_some() || eff.1.is_some() { return Ok(render_line_range(&hdr, &p_disp, &all, eff, cap)); }
    Ok(format!("{hdr} {p_disp}  ({} lines)\n{}", all.len(), condense_output(content, cap, Some((1, all.len())))))
}

/// Resolves `--def` to one definition's line range; ambiguity lists the candidates instead of guessing.
fn def_range(fpath: &str, content: &str, q: &str) -> Result<Slice, String> {
    let name = Path::new(fpath).file_name().and_then(|n| n.to_str()).unwrap_or(fpath);
    let defs = find_defs(name, content, q).ok_or_else(|| format!("{fpath}: no grammar for --def (supported: py, js, ts, tsx, go, rs, java)"))?;
    match defs.as_slice() {
        [] => Err(format!("{fpath}: no definition matches '{q}'")),
        [d] => Ok((Some(d.start), Some(d.end))),
        many => {
            let list: Vec<String> = many.iter().map(|d| format!("  {}@{} ({}-{})", d.path, d.start, d.start, d.end)).collect();
            Err(format!("{fpath}: '{q}' matches {} definitions — pick one with @line:\n{}", many.len(), list.join("\n")))
        }
    }
}

/// What one file argument asks for: its path, text and line range.
#[derive(Debug)]
struct Loaded { path: String, content: String, eff: Slice }

fn load_one(f_arg: &str, o: &ReadOpts) -> Result<Loaded, i32> {
    let (fpath_raw, inline_s, inline_e, inline_tail) = parse_file_slice(f_arg);
    let fpath = check_cli_privacy(&fpath_raw).map_err(|m| { eprintln!("error: {m}"); 2 })?;
    let res = if is_archive_path(fpath) {
        // A Git LFS pointer called data.zip is text.
        read_archive_text(fpath, o.entry.as_deref()).or_else(|e| if o.entry.is_none() { fs::read_to_string(fpath).map_err(|_| e) } else { Err(e) })
    } else { fs::read_to_string(fpath).map_err(|e| e.to_string()) };
    let content = res.map_err(|e| { eprintln!("error: {fpath}: {e}"); 1 })?;
    let explicit = match o.def.as_deref() {
        Some(q) => def_range(fpath, &content, q).map_err(|m| { eprintln!("error: {m}"); 1 })?,
        None => (o.s_line.or(inline_s), o.e_line.or(inline_e)),
    };
    let eff = effective_range(explicit, inline_tail.or(o.tail_n), content.lines().count());
    Ok(Loaded { path: fpath.to_string(), content, eff })
}

pub fn run_cli_read(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let o = match parse_read_args(args) { Ok(o) => o, Err(code) => return code };
    if o.files.is_empty() { eprintln!("error: ek read requires at least one <file>"); return 2; }
    let loaded: Vec<Loaded> = match o.files.iter().map(|f| load_one(f, &o)).collect() { Ok(v) => v, Err(code) => return code };
    let multi = loaded.len() > 1;
    let any_sliced = loaded.iter().any(|l| l.eff.0.is_some() || l.eff.1.is_some());
    let total_raw = loaded.iter().map(|l| l.content.len()).sum();
    let targeted = multi || o.outline || any_sliced || o.grep_pat.is_some() || o.jpath.is_some();
    let cap = o.max_c.unwrap_or(if o.raw_mode { RAW_MAX_OUT } else if targeted { TARGETED_MAX_OUT } else { DEFAULT_MAX_OUT });
    let render = |each: usize| loaded.iter().map(|l| render_block(&l.content, &l.path, &o, l.eff, each)).collect::<Result<Vec<_>, i32>>().map(|b| b.join("\n---\n"));
    let mut out = match render(if multi { usize::MAX } else { cap }) { Ok(v) => v, Err(code) => return code };
    if multi && out.len() > cap {
        out = match render((cap / loaded.len()).max(600)) { Ok(v) => v, Err(code) => return code };
    }
    record_cli_metric(if multi { "read_multiple_files" } else { "read_text_file" }, total_raw, out.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{out}");
    0
}

#[cfg(test)]
mod tests;
