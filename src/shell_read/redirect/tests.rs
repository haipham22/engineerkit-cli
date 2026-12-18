use super::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("ek-redir-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

fn opts(v: Value) -> Map<String, Value> { v.as_object().cloned().unwrap() }

#[test]
fn sh_quote_cases() {
    assert_eq!(sh_quote("a/b-c.d:1_x"), "a/b-c.d:1_x");
    assert_eq!(sh_quote(""), "''");
    assert_eq!(sh_quote("a b"), "'a b'");
    assert_eq!(sh_quote("it's"), r"'it'\''s'");
}

#[test]
fn cli_slice_token_specs() {
    assert_eq!(cli_slice_token("f", &opts(json!({"start_line": 2, "end_line": 9}))), "f:2-9");
    assert_eq!(cli_slice_token("f", &opts(json!({"start_line": 4, "open_end": true}))), "f:4-");
    assert_eq!(cli_slice_token("f", &opts(json!({"start_line": 4}))), "f:4-124");
    assert_eq!(cli_slice_token("f", &opts(json!({"end_line": 8}))), "f:1-8");
    assert_eq!(cli_slice_token("f", &opts(json!({"tail_lines": 3}))), "f:-3");
    assert_eq!(cli_slice_token("my f", &opts(json!({}))), "'my f'");
}

#[test]
fn push_flags_only_when_present_and_typed() {
    let o = opts(json!({"grep": "a b", "context": 2, "bad": 1}));
    let mut s = String::from("cmd");
    push_str_flag(&mut s, &o, "grep", "-g");
    push_num_flag(&mut s, &o, "context", "-C");
    push_str_flag(&mut s, &o, "missing", "-x");
    push_str_flag(&mut s, &o, "context", "-y");
    assert_eq!(s, "cmd -g 'a b' -C 2");
}

#[test]
fn build_read_redirect_cli_batch_args() {
    let t = TempDir::new("cli");
    let a = t.file("a.txt");
    let b = t.file("b c.txt");
    let (anchor, reason, batch) = build_read_redirect(&[a.clone(), b], &Map::new(), &t.0, &t.roots(), true);
    assert_eq!(anchor, a);
    assert!(reason.contains("ek read a.txt 'b c.txt'"), "{reason}");
    assert_eq!(batch, vec!["a.txt".to_string(), "'b c.txt'".to_string()]);
    let (_, reason, batch) = build_read_redirect(std::slice::from_ref(&a), &opts(json!({"json_path": "x.y"})), &t.0, &t.roots(), true);
    assert!(reason.contains("--json-path x.y") && !reason.contains("--outline"), "{reason}");
    assert!(batch.is_empty(), "json_path reads cannot batch");
}

#[test]
fn build_read_redirect_mcp_args() {
    let t = TempDir::new("mcp");
    let a = t.file("d/a.txt");
    let (_, reason, batch) = build_read_redirect(&[a], &opts(json!({"grep": "x", "context": 1, "other": 5})), &t.0, &t.roots(), false);
    assert!(batch.is_empty());
    assert!(reason.contains(r#"Arguments={"context":1,"file":"d/a.txt","grep":"x"})."#), "{reason}");
}

#[test]
fn build_ls_redirect_modes() {
    let t = TempDir::new("ls");
    let d1 = t.dir("one");
    let d2 = t.dir("two");
    let o = opts(json!({"grep": "rs", "start_line": 1, "end_line": 4}));
    let (anchor, r) = build_ls_redirect(std::slice::from_ref(&d1), &o, &t.0, &t.roots(), true);
    assert_eq!(anchor, d1);
    assert!(r.contains("ek ls one -g rs -s 1 -e 4"), "{r}");
    let (_, r) = build_ls_redirect(&[d1, d2], &o, &t.0, &t.roots(), false);
    assert!(r.contains(r#"Arguments={"dir":"one","end_line":4,"grep":"rs","start_line":1}) (call in parallel for 2 dirs: one, two)."#), "{r}");
}

fn gp(pattern: &str, glob: Option<&str>, context: usize, files_only: bool, fixed: bool) -> GrepParsed {
    GrepParsed { pattern: pattern.into(), glob: glob.map(String::from), context, files_only, fixed, pos: Vec::new() }
}

#[test]
fn grep_reasons() {
    let t = TempDir::new("grep");
    let d = t.dir("src");
    let r = build_grep_reason(gp("fn main", None, 0, false, false), &d, &t.0, &t.roots(), true);
    assert_eq!(r, "File CLI Routing: avoid raw shell rg/grep on workspace files — run `ek grep 'fn main' src`.");
    let r = build_grep_reason(gp("x", None, 0, false, false), &d, &t.0, &t.roots(), false);
    assert_eq!(r, r#"File MCP Pilot: avoid shell rg/grep on workspace files — use call_mcp_tool(ServerName='engineerkit_ek', ToolName='grep', Arguments={"dir":"src","pattern":"x"})."#);
}
