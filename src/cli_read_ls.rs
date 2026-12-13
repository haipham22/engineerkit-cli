use crate::cli_output::{
    check_cli_privacy, condense_output, extract_outline, record_cli_metric, select_json_path,
    DEFAULT_MAX_OUT, RAW_MAX_OUT, TARGETED_MAX_OUT,
};
use crate::cli_style::{badge, consume_display_flag, fmt_path, gutter, paint, use_color, B_BLUE, B_YELLOW, DIM, GREEN};
use crate::fs_paths::is_archive_path;
use regex::Regex;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Instant;

pub fn run_cli_ls(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let (mut dir, mut grep_pat, mut s_line, mut e_line, mut i) = (".".to_string(), None::<String>, None::<usize>, None::<usize>, 0usize);
    while i < args.len() {
        match args[i].as_str() {
            "-g" | "--grep" if i + 1 < args.len() => { grep_pat = Some(args[i + 1].clone()); i += 2; }
            "-s" | "--start" | "--start-line" if i + 1 < args.len() => { s_line = args[i + 1].parse().ok(); i += 2; }
            "-e" | "--end" | "--end-line" if i + 1 < args.len() => { e_line = args[i + 1].parse().ok(); i += 2; }
            tok if consume_display_flag(tok) => { i += 1; }
            "-h" | "--help" => { println!("Usage: ek ls [dir] [-g <pattern>] [-s <start>] [-e <end>]"); return 0; }
            tok if !tok.starts_with('-') => { dir = tok.to_string(); i += 1; }
            _ => { i += 1; }
        }
    }
    let clean_dir = match check_cli_privacy(&dir) { Ok(p) => p, Err(msg) => { eprintln!("error: {msg}"); return 2; } };
    let rd = match fs::read_dir(clean_dir) { Ok(r) => r, Err(e) => { eprintln!("error: ls {clean_dir}: {e}"); return 1; } };
    let mut items: Vec<(bool, String)> = rd.filter_map(|e| e.ok()).map(|e| {
        (e.file_type().map(|t| t.is_dir()).unwrap_or(false), e.file_name().to_string_lossy().into_owned())
    }).collect();
    items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let raw_len: usize = items.iter().map(|(_, n)| n.len() + 8).sum();
    if let Some(ref pat) = grep_pat {
        let Ok(rx) = Regex::new(pat) else { eprintln!("error: invalid regex '{pat}'"); return 1 };
        items.retain(|(_, name)| rx.is_match(name));
    }
    let entries: Vec<String> = items.into_iter().map(|(is_dir, name)| {
        if is_dir { format!("{} {}", paint(B_BLUE, "[DIR] "), paint(B_BLUE, &format!("{name}/"))) }
        else { format!("{} {name}", paint(DIM, "[FILE]")) }
    }).collect();
    let total = entries.len();
    let (lo, hi) = (s_line.unwrap_or(1).max(1) - 1, e_line.unwrap_or(total).min(total));
    let sliced = if lo < hi && lo < total { &entries[lo..hi] } else { &[][..] };
    let body = format!("{} {}  ({total} entries)\n{}", badge(B_BLUE, "📁", "LS"), fmt_path(clean_dir), sliced.join("\n"));
    let out = condense_output(&body, DEFAULT_MAX_OUT, None);
    record_cli_metric("list_directory", raw_len, out.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{out}");
    0
}

fn parse_file_slice(arg: &str) -> (String, Option<usize>, Option<usize>, Option<usize>) {
    if Path::new(arg).exists() { return (arg.to_string(), None, None, None); }
    if let Some((base, range)) = arg.rsplit_once(':') {
        if !base.is_empty() && !range.is_empty() {
            if let Some(t) = range.strip_prefix('-').and_then(|s| s.parse::<usize>().ok()).filter(|&n| n > 0) {
                return (base.to_string(), None, None, Some(t));
            }
            if let Some(s) = range.strip_suffix('-').and_then(|s| s.parse::<usize>().ok()).filter(|&n| n > 0) {
                return (base.to_string(), Some(s), None, None);
            }
            if range.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | '.')) {
                let p: Vec<usize> = range.split(['-', '.']).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
                if p.len() == 1 { return (base.to_string(), Some(p[0]), Some(p[0] + 80), None); }
                if p.len() == 2 { return (base.to_string(), Some(p[0]), Some(p[1]), None); }
            }
        }
    }
    (arg.to_string(), None, None, None)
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

fn filter_in_file_grep(raw: &str, fpath: &str, pat: &str, ctx: usize) -> Result<String, String> {
    let rx = Regex::new(pat).map_err(|e| format!("invalid regex '{pat}': {e}"))?;
    let lines: Vec<&str> = raw.lines().collect();
    let (mut keep, mut matches) = (vec![false; lines.len()], 0usize);
    for (idx, line) in lines.iter().enumerate() {
        if rx.is_match(line) {
            matches += 1;
            for flag in &mut keep[idx.saturating_sub(ctx)..(idx + ctx + 1).min(lines.len())] { *flag = true; }
        }
    }
    let hdr = format!("{} {}  (grep /{pat}/: {} of {} lines matched)", badge(B_BLUE, "📖", "READ"), fmt_path(fpath), paint(GREEN, &matches.to_string()), lines.len());
    if matches == 0 { return Ok(hdr); }
    let (mut out, mut prev) = (Vec::new(), None::<usize>);
    for (idx, &k) in keep.iter().enumerate() {
        if k {
            if prev.is_some_and(|p| idx > p + 1) { out.push(if use_color() { paint(DIM, "   ──") } else { "---".to_string() }); }
            let body = if use_color() { rx.replace_all(lines[idx], |caps: &regex::Captures| paint(B_YELLOW, &caps[0])).into_owned() } else { lines[idx].to_string() };
            out.push(format!("{} {body}", gutter(idx + 1, 5)));
            prev = Some(idx);
        }
    }
    Ok(format!("{hdr}\n{}", out.join("\n")))
}

pub fn run_cli_read(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let (mut files, mut outline, mut raw_mode, mut s_line, mut e_line, mut tail_n, mut grep_pat, mut ctx, mut jpath, mut entry, mut max_c, mut i) =
        (Vec::new(), false, false, None::<usize>, None::<usize>, None::<usize>, None::<String>, 0usize, None::<String>, None::<String>, None::<usize>, 0usize);
    while i < args.len() {
        match args[i].as_str() {
            "-o" | "--outline" => { outline = true; i += 1; }
            "--raw" => { raw_mode = true; i += 1; }
            "-s" | "--start" | "--start-line" if i + 1 < args.len() => { s_line = args[i + 1].parse().ok(); i += 2; }
            "-e" | "--end" | "--end-line" if i + 1 < args.len() => { e_line = args[i + 1].parse().ok(); i += 2; }
            "-t" | "--tail" if i + 1 < args.len() => { tail_n = args[i + 1].parse::<usize>().ok().filter(|&n| n > 0); i += 2; }
            "-g" | "--grep" if i + 1 < args.len() => { grep_pat = Some(args[i + 1].clone()); i += 2; }
            "-C" | "--context" if i + 1 < args.len() => { ctx = args[i + 1].parse().unwrap_or(0); i += 2; }
            "--json-path" if i + 1 < args.len() => { jpath = Some(args[i + 1].clone()); i += 2; }
            "--entry" if i + 1 < args.len() => { entry = Some(args[i + 1].clone()); i += 2; }
            "--max" | "--max-chars" if i + 1 < args.len() => { max_c = args[i + 1].parse().ok(); i += 2; }
            tok if consume_display_flag(tok) => { i += 1; }
            "-h" | "--help" => { println!("Usage: ek read <file[:start-end|:-N]...> [-o|--outline] [-s N] [-e N] [-t|--tail N] [-g <pat>] [-C N] [--json-path <p>] [--entry <m>] [--raw]"); return 0; }
            tok if !tok.starts_with('-') => { files.push(tok.to_string()); i += 1; }
            _ => { i += 1; }
        }
    }
    if files.is_empty() { eprintln!("error: ek read requires at least one <file>"); return 2; }

    let (multi, mut any_sliced, mut rendered_blocks, mut total_raw) = (files.len() > 1, false, Vec::new(), 0usize);
    for f_arg in &files {
        let (fpath_raw, inline_s, inline_e, inline_tail) = parse_file_slice(f_arg);
        let fpath = match check_cli_privacy(&fpath_raw) { Ok(p) => p, Err(m) => { eprintln!("error: {m}"); return 2; } };
        let res = if is_archive_path(fpath) { read_archive_text(fpath, entry.as_deref()) } else { fs::read_to_string(fpath).map_err(|e| e.to_string()) };
        let content = match res { Ok(t) => t, Err(e) => { eprintln!("error: {fpath}: {e}"); return 1; } };
        total_raw += content.len();
        let all: Vec<&str> = content.lines().collect();
        let (mut eff_s, mut eff_e) = (s_line.or(inline_s), e_line.or(inline_e));
        if eff_s.is_none() && eff_e.is_none() {
            if let Some(tn) = inline_tail.or(tail_n) {
                eff_s = Some(all.len().saturating_sub(tn).saturating_add(1).max(1));
                eff_e = Some(all.len());
            }
        }
        if eff_s.is_some() || eff_e.is_some() { any_sliced = true; }
        let (hdr, p_disp) = (badge(B_BLUE, "📖", "READ"), fmt_path(fpath));
        let block = if let Some(ref jp) = jpath {
            match select_json_path(&content, jp) { Ok(v) => v, Err(e) => { eprintln!("error: {fpath}: {e}"); return 1; } }
        } else if outline {
            extract_outline(&content, fpath)
        } else if let Some(ref gp) = grep_pat {
            let src = if eff_s.is_some() || eff_e.is_some() {
                let lo = eff_s.unwrap_or(1).max(1).saturating_sub(1).min(all.len());
                let hi = eff_e.unwrap_or(all.len()).min(all.len()).max(lo);
                all[lo..hi].join("\n")
            } else { content };
            match filter_in_file_grep(&src, fpath, gp, ctx) { Ok(v) => v, Err(e) => { eprintln!("error: {e}"); return 1; } }
        } else if eff_s.is_some() || eff_e.is_some() {
            if all.is_empty() {
                format!("{hdr} {p_disp}  (0 lines)")
            } else {
                let (lo, hi) = (eff_s.unwrap_or(1).max(1), eff_e.unwrap_or(all.len()).min(all.len()));
                if lo > all.len() || lo > hi {
                    format!("{hdr} {p_disp}  (lines {lo}..{hi} out of range, total {} lines)", all.len())
                } else {
                    let body: Vec<String> = (lo..=hi).map(|n| format!("{} {}", gutter(n, 4), all[n - 1])).collect();
                    format!("{hdr} {p_disp}  (lines {lo}..{hi} of {})\n{}", all.len(), body.join("\n"))
                }
            }
        } else if multi {
            let cap_per = (TARGETED_MAX_OUT / files.len()).max(1200);
            format!("{hdr} {p_disp}  ({} lines)\n{}", all.len(), condense_output(&content, cap_per, Some(&all)))
        } else {
            let cap = max_c.unwrap_or(if raw_mode { RAW_MAX_OUT } else { DEFAULT_MAX_OUT });
            format!("{hdr} {p_disp}  ({} lines)\n{}", all.len(), condense_output(&content, cap, Some(&all)))
        };
        rendered_blocks.push(block);
    }
    let targeted = multi || outline || any_sliced || grep_pat.is_some() || jpath.is_some();
    let cap = max_c.unwrap_or(if raw_mode { RAW_MAX_OUT } else if targeted { TARGETED_MAX_OUT } else { DEFAULT_MAX_OUT });
    let out = condense_output(&rendered_blocks.join("\n---\n"), cap, None);
    record_cli_metric(if multi { "read_multiple_files" } else { "read_text_file" }, total_raw, out.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{out}");
    0
}
