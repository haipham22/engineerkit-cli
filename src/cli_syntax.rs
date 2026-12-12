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
    let n = chars.len();
    let mut out = String::with_capacity(line.len() + 64);
    out.push_str(FG_TEXT);

    // Detect leading YAML / config key (`  - key_name:` or `  key_name:`)
    let mut i = 0usize;
    while i < n && chars[i] == ' ' {
        out.push(' ');
        i += 1;
    }
    if i + 1 < n && chars[i] == '-' && chars[i + 1] == ' ' {
        out.push_str(FG_PUNCT);
        out.push('-');
        out.push(' ');
        out.push_str(FG_TEXT);
        i += 2;
        while i < n && chars[i] == ' ' {
            out.push(' ');
            i += 1;
        }
    }
    if i < n && (is_ident_start(chars[i]) || chars[i] == '"') {
        let mut k = i;
        if chars[k] != '"' {
            while k < n && (is_ident_cont(chars[k]) || chars[k] == '.') { k += 1; }
            if k > i && k < n && chars[k] == ':' && (k + 1 == n || chars[k + 1] == ' ') {
                let key_s: String = chars[i..k].iter().collect();
                out.push_str(FG_KEY);
                out.push_str(&key_s);
                out.push_str(FG_PUNCT);
                out.push(':');
                out.push_str(FG_TEXT);
                i = k + 1;
            }
        }
    }

    while i < n {
        let c = chars[i];
        // Line comments (`# ...` when preceded by start/space, or `// ...`)
        if (c == '#' && (i == 0 || chars[i - 1] == ' ')) || (c == '/' && i + 1 < n && chars[i + 1] == '/') {
            let rest: String = chars[i..].iter().collect();
            out.push_str(FG_COMMENT);
            out.push_str(&rest);
            return out;
        }
        // Quoted strings
        if c == '"' || c == '\'' {
            let q = c;
            let start = i;
            i += 1;
            while i < n {
                if chars[i] == '\\' && i + 1 < n { i += 2; continue; }
                if chars[i] == q { i += 1; break; }
                i += 1;
            }
            let s: String = chars[start..i].iter().collect();
            out.push_str(FG_STRING);
            out.push_str(&s);
            out.push_str(FG_TEXT);
            continue;
        }
        // Identifiers & keywords
        if is_ident_start(c) {
            let start = i;
            i += 1;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') { i += 1; }
            let word: String = chars[start..i].iter().collect();
            if KEYWORDS.contains(&word.as_str()) {
                out.push_str(FG_KW);
                out.push_str(&word);
                out.push_str(FG_TEXT);
            } else {
                out.push_str(&word);
            }
            continue;
        }
        // Numbers
        if c.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '.') { i += 1; }
            let num: String = chars[start..i].iter().collect();
            out.push_str(FG_NUM);
            out.push_str(&num);
            out.push_str(FG_TEXT);
            continue;
        }
        out.push(c);
        i += 1;
    }
    out
}
