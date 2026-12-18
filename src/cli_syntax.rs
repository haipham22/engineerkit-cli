use crate::cli_style::use_color;

const FG_TEXT: &str = "\x1b[38;2;212;218;226m";
const FG_COMMENT: &str = "\x1b[38;2;142;150;160m";
const FG_STRING: &str = "\x1b[38;2;181;228;140m";
const FG_KEY: &str = "\x1b[38;2;152;195;121m";
const FG_KW: &str = "\x1b[38;2;198;120;221m";
const FG_NUM: &str = "\x1b[38;2;229;192;123m";
const FG_PUNCT: &str = "\x1b[38;2;171;178;191m";

const KEYWORDS: &[&str] = &[
    "fn", "pub", "let", "mut", "const", "static", "use", "mod", "struct", "enum", "impl", "trait",
    "match", "if", "else", "for", "while", "loop", "in", "return", "break", "continue", "async",
    "await", "where", "type", "Self", "self", "super", "crate", "def", "class", "import", "from",
    "as", "with", "try", "except", "finally", "raise", "pass", "yield", "lambda", "and", "or",
    "not", "is", "None", "True", "False", "true", "false", "null", "undefined", "function", "var",
    "export", "default", "interface", "extends", "implements", "new", "typeof", "package", "func",
    "defer", "go", "select", "case", "switch",
];

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}

fn is_ident_cont(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
}

/// Foreground-only syntax highlighter: never emits `\x1b[0m`, preserving any active row background.
pub fn highlight_code_fg(line: &str) -> String {
    if !use_color() || line.is_empty() {
        return line.to_string();
    }
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len() + 64);
    out.push_str(FG_TEXT);
    let mut i = push_leading_key(&chars, &mut out);
    while i < chars.len() {
        if is_comment_start(&chars, i) {
            push_colored(&mut out, FG_COMMENT, &chars[i..], None);
            return out;
        }
        i = push_token(&chars, i, &mut out);
    }
    out
}

fn push_colored(out: &mut String, color: &str, seg: &[char], reset: Option<&str>) {
    out.push_str(color);
    out.extend(seg.iter());
    if let Some(r) = reset { out.push_str(r); }
}

fn skip_spaces(chars: &[char], mut i: usize, out: &mut String) -> usize {
    while i < chars.len() && chars[i] == ' ' {
        out.push(' ');
        i += 1;
    }
    i
}

/// Detect leading YAML / config key (`  - key_name:` or `  key_name:`); returns the resume index.
fn push_leading_key(chars: &[char], out: &mut String) -> usize {
    let n = chars.len();
    let mut i = skip_spaces(chars, 0, out);
    if i + 1 < n && chars[i] == '-' && chars[i + 1] == ' ' {
        out.push_str(FG_PUNCT);
        out.push_str("- ");
        out.push_str(FG_TEXT);
        i = skip_spaces(chars, i + 2, out);
    }
    if i >= n || !is_ident_start(chars[i]) { return i; }
    let k = scan_while(chars, i, |c| is_ident_cont(c) || c == '.');
    let is_key = k > i && k < n && chars[k] == ':' && (k + 1 == n || chars[k + 1] == ' ');
    if !is_key { return i; }
    push_colored(out, FG_KEY, &chars[i..k], None);
    out.push_str(FG_PUNCT);
    out.push(':');
    out.push_str(FG_TEXT);
    k + 1
}

fn scan_while(chars: &[char], mut i: usize, pred: impl Fn(char) -> bool) -> usize {
    while i < chars.len() && pred(chars[i]) { i += 1; }
    i
}

/// Line comments (`# ...` when preceded by start/space, or `// ...`).
fn is_comment_start(chars: &[char], i: usize) -> bool {
    match chars[i] {
        '#' => i == 0 || chars[i - 1] == ' ',
        '/' => chars.get(i + 1) == Some(&'/'),
        _ => false,
    }
}

/// End index (exclusive) of a quoted string starting at `start`, honoring backslash escapes.
fn scan_string(chars: &[char], start: usize) -> usize {
    let (q, n) = (chars[start], chars.len());
    let mut i = start + 1;
    while i < n {
        if chars[i] == '\\' && i + 1 < n { i += 2; continue; }
        i += 1;
        if chars[i - 1] == q { break; }
    }
    i
}

/// Emits one token (string, identifier/keyword, number, or single char) and returns the next index.
fn push_token(chars: &[char], i: usize, out: &mut String) -> usize {
    let c = chars[i];
    if c == '"' || c == '\'' {
        let end = scan_string(chars, i);
        push_colored(out, FG_STRING, &chars[i..end], Some(FG_TEXT));
        return end;
    }
    if is_ident_start(c) {
        let end = scan_while(chars, i + 1, |c| c.is_ascii_alphanumeric() || c == '_');
        let word: String = chars[i..end].iter().collect();
        if KEYWORDS.contains(&word.as_str()) {
            push_colored(out, FG_KW, &chars[i..end], Some(FG_TEXT));
        } else {
            out.push_str(&word);
        }
        return end;
    }
    if c.is_ascii_digit() {
        let end = scan_while(chars, i + 1, |c| c.is_ascii_alphanumeric() || c == '.');
        push_colored(out, FG_NUM, &chars[i..end], Some(FG_TEXT));
        return end;
    }
    out.push(c);
    i + 1
}

#[cfg(test)]
mod tests;
