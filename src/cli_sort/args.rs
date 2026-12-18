use super::{apply_flag_char, parse_key_col, SortOpts};
use crate::cli_style::consume_display_flag;

fn key_arg(raw: &str, shown: &str) -> Result<usize, i32> {
    parse_key_col(raw).ok_or_else(|| {
        eprintln!("error: invalid {shown}");
        2
    })
}

/// Bundled short flags such as `-unr`.
fn is_bundled_flags(tok: &str) -> bool {
    tok.starts_with('-') && !tok.starts_with("--") && tok.len() > 2
        && tok[1..].chars().all(|c| matches!(c, 'u' | 'n' | 'h' | 'r' | 'i' | 'f' | 'w'))
}

/// Long/short boolean switches; returns false when `tok` is not one.
fn apply_switch(tok: &str, opts: &mut SortOpts) -> bool {
    let c = match tok {
        "-u" | "--unique" => 'u',
        "-n" | "--numeric" => 'n',
        "-h" | "--human-numeric" => 'h',
        "-r" | "--reverse" => 'r',
        "-i" | "-f" | "--ignore-case" => 'i',
        "-w" | "--write" | "--in-place" => 'w',
        _ => return false,
    };
    apply_flag_char(c, opts)
}

/// Options taking a value from the next argument; returns false when not applicable.
fn apply_valued(tok: &str, v: &str, opts: &mut SortOpts) -> Result<bool, i32> {
    match tok {
        "-k" | "--key" => opts.key_col = Some(key_arg(v, &format!("-k '{v}'"))?),
        "-t" | "--sep" | "--field-separator" => opts.sep = Some(v.to_string()),
        "-s" | "--start" | "--start-line" => opts.s_line = v.parse().ok(),
        "-e" | "--end" | "--end-line" => opts.e_line = v.parse().ok(),
        "--max" | "--max-chars" => opts.max_c = v.parse().ok(),
        _ => return Ok(false),
    }
    Ok(true)
}

/// Attached-value forms (`--key=N`, `-kN`, `--sep=X`, `-tX`); returns false when not applicable.
fn apply_attached(tok: &str, opts: &mut SortOpts) -> Result<bool, i32> {
    if let Some(v) = tok.strip_prefix("--key=") {
        opts.key_col = Some(key_arg(v, tok)?);
    } else if let Some(v) = tok.strip_prefix("-k").filter(|v| !v.is_empty()) {
        opts.key_col = Some(key_arg(v, tok)?);
    } else if let Some(v) = tok.strip_prefix("--sep=") {
        opts.sep = Some(v.to_string());
    } else if let Some(v) = tok.strip_prefix("-t").filter(|v| !v.is_empty()) {
        opts.sep = Some(v.to_string());
    } else {
        return Ok(false);
    }
    Ok(true)
}

/// Applies the argument at `args[i]`; returns how many args it consumed, or `Err(exit_code)`.
fn apply_sort_arg(args: &[String], i: usize, opts: &mut SortOpts, files: &mut Vec<String>) -> Result<usize, i32> {
    let tok = args[i].as_str();
    if tok == "--help" {
        println!("Usage: ek sort [file...] [-u] [-n] [-h] [-r] [-i] [-k <col>] [-t <sep>] [-w|--write] [-s <start>] [-e <end>]");
        return Err(0);
    }
    if apply_switch(tok, opts) { return Ok(1); }
    if let Some(v) = args.get(i + 1) {
        if apply_valued(tok, v, opts)? { return Ok(2); }
    }
    if apply_attached(tok, opts)? { return Ok(1); }
    if is_bundled_flags(tok) {
        tok[1..].chars().for_each(|c| { apply_flag_char(c, opts); });
    } else if !consume_display_flag(tok) && tok != "-" {
        if tok.starts_with('-') { eprintln!("error: unknown option '{tok}'"); return Err(2); }
        files.push(tok.to_string());
    }
    Ok(1)
}

pub(super) fn parse_sort_args(args: &[String]) -> Result<(SortOpts, Vec<String>), i32> {
    let (mut opts, mut files, mut i) = (SortOpts::default(), Vec::new(), 0usize);
    while i < args.len() { i += apply_sort_arg(args, i, &mut opts, &mut files)?; }
    Ok((opts, files))
}

#[cfg(test)]
mod tests;
