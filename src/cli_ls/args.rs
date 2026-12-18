use super::{parse_sort_mode, SortBy};
use crate::cli_style::consume_display_flag;

pub(super) struct LsOpts {
    pub dir: String, pub grep_pat: Option<String>, pub s_line: Option<usize>, pub e_line: Option<usize>,
    pub max_c: Option<usize>, pub recursive: bool, pub reverse: bool, pub sort_by: SortBy,
}

fn sort_arg(val: &str) -> Result<SortBy, i32> {
    parse_sort_mode(val).ok_or_else(|| {
        eprintln!("error: invalid --sort '{val}' (expected name|lines|size|mtime)");
        2
    })
}

/// Bundled short flags such as `-Rr` / `-rR`.
fn is_bundled_rr(tok: &str) -> bool {
    tok.starts_with('-') && !tok.starts_with("--") && tok.len() > 2 && tok[1..].chars().all(|c| matches!(c, 'R' | 'r'))
}

/// Applies the argument at `args[i]`; returns how many args it consumed, or `Err(exit_code)`.
fn apply_ls_arg(args: &[String], i: usize, o: &mut LsOpts) -> Result<usize, i32> {
    match (args[i].as_str(), args.get(i + 1)) {
        ("-R" | "--recursive", _) => o.recursive = true,
        ("-r" | "--reverse", _) => o.reverse = true,
        ("--sort", Some(v)) => { o.sort_by = sort_arg(v)?; return Ok(2); }
        (tok, _) if tok.starts_with("--sort=") => o.sort_by = sort_arg(&tok["--sort=".len()..])?,
        ("-g" | "--grep", Some(v)) => { o.grep_pat = Some(v.clone()); return Ok(2); }
        ("-s" | "--start" | "--start-line", Some(v)) => { o.s_line = v.parse().ok(); return Ok(2); }
        ("-e" | "--end" | "--end-line", Some(v)) => { o.e_line = v.parse().ok(); return Ok(2); }
        ("--max" | "--max-chars", Some(v)) => { o.max_c = v.parse().ok(); return Ok(2); }
        (tok, _) if is_bundled_rr(tok) => {
            o.recursive |= tok.contains('R');
            o.reverse |= tok.contains('r');
        }
        (tok, _) if consume_display_flag(tok) => {}
        ("-h" | "--help", _) => {
            println!("Usage: ek ls [dir] [-R] [--sort name|lines|size|mtime] [-r] [-g <pattern>] [-s <start>] [-e <end>]");
            return Err(0);
        }
        (tok, _) if !tok.starts_with('-') => o.dir = tok.to_string(),
        _ => {}
    }
    Ok(1)
}

pub(super) fn parse_ls_args(args: &[String]) -> Result<LsOpts, i32> {
    let mut o = LsOpts { dir: ".".to_string(), grep_pat: None, s_line: None, e_line: None, max_c: None, recursive: false, reverse: false, sort_by: SortBy::Name };
    let mut i = 0usize;
    while i < args.len() { i += apply_ls_arg(args, i, &mut o)?; }
    Ok(o)
}

#[cfg(test)]
mod tests;
