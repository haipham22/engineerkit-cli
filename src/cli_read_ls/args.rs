use crate::cli_style::consume_display_flag;

#[derive(Default)]
pub(super) struct ReadOpts {
    pub files: Vec<String>, pub outline: bool, pub raw_mode: bool, pub s_line: Option<usize>, pub e_line: Option<usize>,
    pub tail_n: Option<usize>, pub grep_pat: Option<String>, pub ctx: usize, pub jpath: Option<String>,
    pub entry: Option<String>, pub max_c: Option<usize>, pub def: Option<String>,
}

/// Options taking a value from the next argument; returns false when not applicable.
fn apply_valued(tok: &str, v: &str, o: &mut ReadOpts) -> bool {
    match tok {
        "-s" | "--start" | "--start-line" => o.s_line = v.parse().ok(),
        "-e" | "--end" | "--end-line" => o.e_line = v.parse().ok(),
        "-t" | "--tail" => o.tail_n = v.parse::<usize>().ok().filter(|&n| n > 0),
        "-g" | "--grep" => o.grep_pat = Some(v.to_string()),
        "-C" | "--context" => o.ctx = v.parse().unwrap_or(0),
        "--json-path" => o.jpath = Some(v.to_string()),
        "--entry" => o.entry = Some(v.to_string()),
        "-d" | "--def" => o.def = Some(v.to_string()),
        "--max" | "--max-chars" => o.max_c = v.parse().ok(),
        _ => return false,
    }
    true
}

/// Applies the argument at `args[i]`; returns how many args it consumed, or `Err(exit_code)`.
fn apply_read_arg(args: &[String], i: usize, o: &mut ReadOpts) -> Result<usize, i32> {
    let tok = args[i].as_str();
    match tok {
        "-o" | "--outline" => { o.outline = true; return Ok(1); }
        "--raw" => { o.raw_mode = true; return Ok(1); }
        _ => {}
    }
    if args.get(i + 1).is_some_and(|v| apply_valued(tok, v, o)) { return Ok(2); }
    if consume_display_flag(tok) { return Ok(1); }
    if matches!(tok, "-h" | "--help") {
        println!("Usage: ek read <file[:start-end|:-N]...> [-o|--outline] [-s N] [-e N] [-t|--tail N] [-g <pat>] [-C N] [--json-path <p>] [--entry <m>] [-d|--def <Name|Outer/name|name@line>] [--raw]");
        return Err(0);
    }
    if !tok.starts_with('-') { o.files.push(tok.to_string()); }
    Ok(1)
}

pub(super) fn parse_read_args(args: &[String]) -> Result<ReadOpts, i32> {
    let (mut o, mut i) = (ReadOpts::default(), 0usize);
    while i < args.len() { i += apply_read_arg(args, i, &mut o)?; }
    Ok(o)
}

#[cfg(test)]
mod tests;
