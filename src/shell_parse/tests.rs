use super::*;
use std::fs;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("ek-shparse-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        fs::create_dir_all(&p).unwrap();
        TempDir(fs::canonicalize(&p).unwrap())
    }
    fn file(&self, rel: &str) -> String {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, "x\n").unwrap();
        p.to_string_lossy().into_owned()
    }
    fn dir(&self, rel: &str) -> String {
        let p = self.0.join(rel);
        fs::create_dir_all(&p).unwrap();
        p.to_string_lossy().into_owned()
    }
    fn roots(&self) -> Vec<PathBuf> { vec![self.0.clone()] }
}

impl Drop for TempDir {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn toks(s: &[&str]) -> Vec<String> { s.iter().map(|t| t.to_string()).collect() }

fn num(m: &Map<String, Value>, k: &str) -> Option<u64> { m.get(k).and_then(Value::as_u64) }

#[test]
fn ls_flag_ok_accepts_only_safe_flags() {
    assert!(ls_flag_ok("-la"));
    assert!(ls_flag_ok("-1Fhp"));
    assert!(!ls_flag_ok("-R"));
    assert!(!ls_flag_ok("-lt"));
    assert!(ls_flag_ok("--all"));
    assert!(ls_flag_ok("--color=auto"));
    assert!(!ls_flag_ok("--sort=size"));
}

#[test]
fn parse_ls_defaults_to_cwd_and_resolves_dirs() {
    let t = TempDir::new("ls1");
    let sub = t.dir("sub");
    let cwd = t.0.to_string_lossy().into_owned();
    assert_eq!(parse_ls(&toks(&["ls"]), &t.0, &t.roots()), Some(vec![cwd]));
    assert_eq!(parse_ls(&toks(&["ls", "-la", "sub"]), &t.0, &t.roots()), Some(vec![sub.clone()]));
    // duplicates collapse
    assert_eq!(parse_ls(&toks(&["ls", "sub", "./sub"]), &t.0, &t.roots()), Some(vec![sub]));
    // a lone "-" is a path operand, not a flag, and resolve_in_roots rejects it
    assert_eq!(parse_ls(&toks(&["ls", "-"]), &t.0, &t.roots()), None);
}

#[test]
fn parse_ls_rejects_unsafe_flags_files_and_outside_paths() {
    let t = TempDir::new("ls2");
    t.file("a.txt");
    assert_eq!(parse_ls(&toks(&["ls", "-R"]), &t.0, &t.roots()), None);
    assert_eq!(parse_ls(&toks(&["ls", "a.txt"]), &t.0, &t.roots()), None);
    assert_eq!(parse_ls(&toks(&["ls", "/definitely/not/under/root"]), &t.0, &t.roots()), None);
    let many: Vec<String> = std::iter::once("ls".to_string()).chain((0..11).map(|i| format!("d{i}"))).collect();
    assert_eq!(parse_ls(&many, &t.0, &t.roots()), None);
}

#[test]
fn parse_ls_double_dash_treats_rest_as_paths() {
    let t = TempDir::new("ls3");
    let d = t.dir("-R");
    assert_eq!(parse_ls(&toks(&["ls", "--", "-R"]), &t.0, &t.roots()), Some(vec![d]));
}

#[test]
fn parse_cat_nl_collects_files() {
    let t = TempDir::new("cat");
    let a = t.file("a.txt");
    let b = t.file("b.rs");
    let (files, opts) = parse_cat_nl(&toks(&["cat", "-n", "a.txt", "--", "b.rs"]), &t.0, &t.roots()).unwrap();
    assert_eq!(files, vec![a, b]);
    assert!(opts.is_empty());
    assert!(parse_cat_nl(&toks(&["cat"]), &t.0, &t.roots()).is_none());
    assert!(parse_cat_nl(&toks(&["cat", "img.PNG"]), &t.0, &t.roots()).is_none());
    assert!(parse_cat_nl(&toks(&["cat", "/outside/x"]), &t.0, &t.roots()).is_none());
    let many: Vec<String> = std::iter::once("cat".to_string()).chain((0..11).map(|i| format!("f{i}"))).collect();
    assert!(parse_cat_nl(&many, &t.0, &t.roots()).is_none());
}

#[test]
fn unsupported_head_tail_flags() {
    for f in ["-f", "-F", "--follow", "-c", "--bytes", "-c5", "--bytes=3", "--follow=name"] {
        assert!(is_unsupported_head_tail_flag(f), "{f}");
    }
    assert!(!is_unsupported_head_tail_flag("-n"));
}

#[test]
fn parse_line_count_variants() {
    assert_eq!(parse_line_count("5"), Some((5, false)));
    assert_eq!(parse_line_count("+7"), Some((7, true)));
    assert_eq!(parse_line_count("0"), Some((1, false)));
    assert_eq!(parse_line_count(""), None);
    assert_eq!(parse_line_count("+"), None);
    assert_eq!(parse_line_count("x1"), None);
}

#[test]
fn head_tail_count_token_forms() {
    let t = toks(&["head", "-n", "4", "-12", "-n+3", "file", "-x", "-n"]);
    assert_eq!(head_tail_count_token(&t, 1), Some(Some(("4", 2))));
    assert_eq!(head_tail_count_token(&t, 3), Some(Some(("12", 1))));
    assert_eq!(head_tail_count_token(&t, 4), Some(Some(("+3", 1))));
    assert_eq!(head_tail_count_token(&t, 5), Some(None));
    assert_eq!(head_tail_count_token(&t, 6), None);
    // trailing -n without a value is an unsupported flag
    assert_eq!(head_tail_count_token(&t, 7), None);
}

#[test]
fn parse_head_variants() {
    let t = TempDir::new("head");
    let a = t.file("a.txt");
    let (files, o) = parse_head_tail("head", &toks(&["head", "-n", "5", "a.txt"]), &t.0, &t.roots(), false).unwrap();
    assert_eq!(files, vec![a.clone()]);
    assert_eq!((num(&o, "start_line"), num(&o, "end_line")), (Some(1), Some(5)));
    let (_, o) = parse_head_tail("head", &toks(&["head", "-20", "a.txt"]), &t.0, &t.roots(), false).unwrap();
    assert_eq!(num(&o, "end_line"), Some(20));
    let (_, o) = parse_head_tail("head", &toks(&["head", "--lines", "3", "--", "a.txt"]), &t.0, &t.roots(), false).unwrap();
    assert_eq!(num(&o, "end_line"), Some(3));
    let (_, o) = parse_head_tail("head", &toks(&["head", "a.txt"]), &t.0, &t.roots(), false).unwrap();
    assert_eq!(num(&o, "end_line"), Some(10));
}

#[test]
fn parse_tail_variants() {
    let t = TempDir::new("tail");
    t.file("a.txt");
    let (_, o) = parse_head_tail("tail", &toks(&["tail", "-n", "7", "a.txt"]), &t.0, &t.roots(), false).unwrap();
    assert_eq!(num(&o, "tail_lines"), Some(7));
    assert!(!o.contains_key("start_line"));
    let (_, o) = parse_head_tail("tail", &toks(&["tail", "-n", "+3", "a.txt"]), &t.0, &t.roots(), false).unwrap();
    assert_eq!(num(&o, "start_line"), Some(3));
    assert_eq!(o.get("open_end"), Some(&Value::Bool(true)));
}

#[test]
fn parse_head_tail_rejections_and_stdin() {
    let t = TempDir::new("htrej");
    t.file("a.txt");
    t.file("b.txt");
    t.file("p.png");
    let r = t.roots();
    assert!(parse_head_tail("tail", &toks(&["tail", "-f", "a.txt"]), &t.0, &r, false).is_none());
    assert!(parse_head_tail("head", &toks(&["head", "-c", "5", "a.txt"]), &t.0, &r, false).is_none());
    assert!(parse_head_tail("head", &toks(&["head", "-n", "abc", "a.txt"]), &t.0, &r, false).is_none());
    assert!(parse_head_tail("head", &toks(&["head", "-q", "a.txt"]), &t.0, &r, false).is_none());
    assert!(parse_head_tail("head", &toks(&["head", "a.txt", "b.txt"]), &t.0, &r, false).is_none());
    assert!(parse_head_tail("head", &toks(&["head", "p.png"]), &t.0, &r, false).is_none());
    assert!(parse_head_tail("head", &toks(&["head", "-n", "3"]), &t.0, &r, false).is_none());
    let (files, o) = parse_head_tail("head", &toks(&["head", "-n", "3"]), &t.0, &r, true).unwrap();
    assert!(files.is_empty());
    assert_eq!(num(&o, "end_line"), Some(3));
}

#[test]
fn parse_sed_print_ranges() {
    let t = TempDir::new("sed");
    let a = t.file("a.txt");
    let r = t.roots();
    let (files, o) = parse_sed(&toks(&["sed", "-n", "5,10p", "a.txt"]), &t.0, &r, false).unwrap();
    assert_eq!(files, vec![a]);
    assert_eq!((num(&o, "start_line"), num(&o, "end_line")), (Some(5), Some(10)));
    let (_, o) = parse_sed(&toks(&["sed", "--quiet", "4p", "a.txt"]), &t.0, &r, false).unwrap();
    assert_eq!((num(&o, "start_line"), num(&o, "end_line")), (Some(4), Some(4)));
    // reversed range clamps hi up to lo
    let (_, o) = parse_sed(&toks(&["sed", "-ne", "9,2p", "a.txt"]), &t.0, &r, false).unwrap();
    assert_eq!((num(&o, "start_line"), num(&o, "end_line")), (Some(9), Some(9)));
    let (_, o) = parse_sed(&toks(&["sed", "-n", "-e", "0p", "a.txt"]), &t.0, &r, false).unwrap();
    assert_eq!(num(&o, "start_line"), Some(1));
    let (files, _) = parse_sed(&toks(&["sed", "-n", "1,2p"]), &t.0, &r, true).unwrap();
    assert!(files.is_empty());
}

#[test]
fn parse_sed_rejections() {
    let t = TempDir::new("sedrej");
    t.file("a.txt");
    let r = t.roots();
    assert!(parse_sed(&toks(&["sed", "5p", "a.txt"]), &t.0, &r, false).is_none(), "not quiet");
    assert!(parse_sed(&toks(&["sed", "-i", "-n", "5p", "a.txt"]), &t.0, &r, false).is_none());
    assert!(parse_sed(&toks(&["sed", "-n", "s/a/b/", "a.txt"]), &t.0, &r, false).is_none());
    assert!(parse_sed(&toks(&["sed", "-n"]), &t.0, &r, false).is_none(), "no expression");
    assert!(parse_sed(&toks(&["sed", "-n", "1p"]), &t.0, &r, false).is_none(), "stdin not allowed");
}

#[test]
fn grep_basic_pattern_and_operands() {
    let g = parse_grep_tokens(&toks(&["grep", "foo"])).unwrap();
    assert_eq!(g.pattern, "foo");
    assert!(g.pos.is_empty() && !g.fixed && !g.files_only && g.glob.is_none() && g.context == 0);
    let g = parse_grep_tokens(&toks(&["rg", "-e", "pat", "dir"])).unwrap();
    assert_eq!((g.pattern.as_str(), g.pos.clone()), ("pat", vec!["dir".to_string()]));
    let g = parse_grep_tokens(&toks(&["rg", "x", "--", "-y", "z"])).unwrap();
    assert_eq!(g.pos, vec!["-y".to_string(), "z".to_string()]);
}

#[test]
fn grep_options() {
    let g = parse_grep_tokens(&toks(&["rg", "-g", "*.rs", "-C", "3", "-l", "-F", "foo"])).unwrap();
    assert_eq!(g.glob.as_deref(), Some("*.rs"));
    assert_eq!(g.context, 3);
    assert!(g.files_only && g.fixed);
    let g = parse_grep_tokens(&toks(&["grep", "--context", "99", "--include", "*.py", "x"])).unwrap();
    assert_eq!(g.context, 5, "context capped at 5");
    assert_eq!(g.glob.as_deref(), Some("*.py"));
    let g = parse_grep_tokens(&toks(&["grep", "-ilF", "x"])).unwrap();
    assert!(g.files_only && g.fixed);
    let g = parse_grep_tokens(&toks(&["grep", "--files-with-matches", "--fixed-strings", "x"])).unwrap();
    assert!(g.files_only && g.fixed);
    // non-numeric -C falls back to short-flag handling; its value becomes the pattern
    let g = parse_grep_tokens(&toks(&["grep", "-C", "abc"])).unwrap();
    assert_eq!((g.pattern.as_str(), g.context), ("abc", 0));
    // second -e is treated as a short flag; its arg becomes a positional
    let g = parse_grep_tokens(&toks(&["grep", "-e", "a", "-e", "b"])).unwrap();
    assert_eq!((g.pattern.as_str(), g.pos.clone()), ("a", vec!["b".to_string()]));
}

#[test]
fn grep_rejections() {
    assert!(parse_grep_tokens(&toks(&["grep", "-v", "x"])).is_none());
    assert!(parse_grep_tokens(&toks(&["grep", "--count", "x"])).is_none());
    assert!(parse_grep_tokens(&toks(&["grep", "-in", "-c2", "x"])).is_none(), "combined short flag with c");
    assert!(parse_grep_tokens(&toks(&["grep"])).is_none());
    assert!(parse_grep_tokens(&toks(&["grep", "-i"])).is_none());
}

#[test]
fn jq_filter_parsing() {
    assert_eq!(parse_jq_filter(&toks(&["jq", ".foo"])), Some("foo".into()));
    assert_eq!(parse_jq_filter(&toks(&["jq", "-r", "-c", "-M", ".a[].b"])), Some("a.*.b".into()));
    assert_eq!(parse_jq_filter(&toks(&["jq", ".a | .b"])), None);
    assert_eq!(parse_jq_filter(&toks(&["jq", "-S", ".a"])), None);
    assert_eq!(parse_jq_filter(&toks(&["jq", ".a", ".b"])), None);
    assert_eq!(parse_jq_filter(&toks(&["jq"])), None);
    assert_eq!(parse_jq_filter(&toks(&["jq", "keys"])), None);
}
