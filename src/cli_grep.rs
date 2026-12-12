use crate::cli_output::{check_cli_privacy, condense_output, record_cli_metric, TARGETED_MAX_OUT};
use crate::cli_style::{badge, consume_display_flag, fmt_path, paint, use_color, B_CYAN, B_YELLOW, CYAN, DIM, GREEN, YELLOW};
use crate::fs_paths::has_binary_ext;
use crate::privacy;
use crate::scout_match::DEFAULT_PATTERNS;
use crate::write_helpers::glob_regex;
use regex::{Regex, RegexBuilder};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

const MAX_SCAN_FILE_BYTES: u64 = 2 * 1024 * 1024;

fn collect_search_files(base: &Path, cur: &Path, glob_rx: Option<&Regex>, out: &mut Vec<PathBuf>) {
    if cur.is_file() { out.push(cur.to_path_buf()); return; }
    let Ok(rd) = fs::read_dir(cur) else { return };
    let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|x| x.path())).collect();
    entries.sort();
    for p in entries {
        let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
        if p.is_dir() {
            if !DEFAULT_PATTERNS.contains(&name) { collect_search_files(base, &p, glob_rx, out); }
        } else if p.is_file() && !has_binary_ext(name) && !privacy::is_privacy_sensitive(name) {
            if p.metadata().map(|m| m.len() > MAX_SCAN_FILE_BYTES).unwrap_or(true) { continue; }
            if let Some(grx) = glob_rx {
                let rel = p.strip_prefix(base).unwrap_or(&p).to_string_lossy().replace('\\', "/");
                if !grx.is_match(name) && !grx.is_match(&rel) { continue; }
            }
            out.push(p);
        }
    }
}

pub fn run_cli_grep(args: &[String]) -> i32 {
    let t0 = Instant::now();
    let (mut pat, mut scope_dir, mut glob_pat, mut ctx, mut files_only, mut fixed, mut icase, mut max_c, mut i) =
        (None::<String>, ".".to_string(), None::<String>, 0usize, false, false, false, TARGETED_MAX_OUT, 0usize);
    while i < args.len() {
        match args[i].as_str() {
            "-e" | "--pattern" if i + 1 < args.len() => { pat = Some(args[i + 1].clone()); i += 2; }
            "-g" | "--glob" if i + 1 < args.len() => { glob_pat = Some(args[i + 1].clone()); i += 2; }
            "-C" | "--context" if i + 1 < args.len() => { ctx = args[i + 1].parse().unwrap_or(0).min(8); i += 2; }
            "-l" | "--files-only" | "--files-with-matches" => { files_only = true; i += 1; }
            "-F" | "--fixed" | "--fixed-strings" => { fixed = true; i += 1; }
            "-i" | "--ignore-case" => { icase = true; i += 1; }
            "--max" | "--max-chars" if i + 1 < args.len() => { max_c = args[i + 1].parse().unwrap_or(TARGETED_MAX_OUT); i += 2; }
            tok if consume_display_flag(tok) => { i += 1; }
            "-h" | "--help" => { println!("Usage: ek grep <pattern> [dir_or_file] [-g <glob>] [-C <ctx>] [-l] [-F] [-i]"); return 0; }
            tok if !tok.starts_with('-') => {
                if pat.is_none() { pat = Some(tok.to_string()); } else { scope_dir = tok.to_string(); }
                i += 1;
            }
            _ => { i += 1; }
        }
    }
    let Some(raw_pat) = pat else { eprintln!("error: ek grep requires <pattern>"); return 2 };
    let clean_dir = match check_cli_privacy(&scope_dir) { Ok(p) => p, Err(msg) => { eprintln!("error: {msg}"); return 2; } };
    let expr = if fixed { regex::escape(&raw_pat) } else { raw_pat };
    let rx = match RegexBuilder::new(&expr).case_insensitive(icase).build() { Ok(r) => r, Err(e) => { eprintln!("error: invalid regex: {e}"); return 1; } };
    let glob_rx = glob_pat.as_deref().and_then(glob_regex);
    let base_path = Path::new(clean_dir);
    if !base_path.exists() { eprintln!("error: path does not exist: {clean_dir}"); return 1; }
    let mut files = Vec::new();
    collect_search_files(base_path, base_path, glob_rx.as_ref(), &mut files);

    let (mut match_count, mut file_hits, mut out_lines, mut raw_scanned) = (0usize, 0usize, Vec::new(), 0usize);
    for fp in files {
        let Ok(bytes) = fs::read(&fp) else { continue };
        if bytes.iter().take(512).any(|&b| b == 0) { continue; }
        let text = String::from_utf8_lossy(&bytes);
        raw_scanned += text.len();
        let rel = if base_path.is_file() {
            fp.file_name().unwrap_or(fp.as_os_str()).to_string_lossy().into_owned()
        } else {
            fp.strip_prefix(base_path).unwrap_or(&fp).to_string_lossy().replace('\\', "/")
        };
        let lines: Vec<&str> = text.lines().collect();
        let (mut keep, mut f_matches) = (vec![false; lines.len()], 0usize);
        for (idx, line) in lines.iter().enumerate() {
            if rx.is_match(line) {
                f_matches += 1;
                if files_only { break; }
                for flag in &mut keep[idx.saturating_sub(ctx)..(idx + ctx + 1).min(lines.len())] { *flag = true; }
            }
        }
        if f_matches > 0 {
            file_hits += 1;
            match_count += f_matches;
            if files_only {
                out_lines.push(paint(CYAN, &rel));
            } else {
                for (idx, &k) in keep.iter().enumerate() {
                    if k {
                        let body = if use_color() { rx.replace_all(lines[idx], |caps: &regex::Captures| paint(B_YELLOW, &caps[0])).into_owned() } else { lines[idx].to_string() };
                        out_lines.push(format!("{}:{}: {body}", paint(CYAN, &rel), paint(YELLOW, &(idx + 1).to_string())));
                    }
                }
            }
        }
    }
    let (hdr, p_disp) = (badge(B_CYAN, "🔍", "GREP"), fmt_path(clean_dir));
    let body = if match_count == 0 {
        format!("{hdr} 0 match(es) under {p_disp}\n{}", paint(DIM, "(no matches)"))
    } else {
        format!("{hdr} {} match(es) in {file_hits} file(s) under {p_disp}\n{}", paint(GREEN, &match_count.to_string()), out_lines.join("\n"))
    };
    let out = condense_output(&body, max_c, None);
    record_cli_metric("grep_files", raw_scanned, out.len(), t0.elapsed().as_secs_f64() * 1000.0, false, None);
    println!("{out}");
    0
}
