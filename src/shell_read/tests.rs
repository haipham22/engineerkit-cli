use super::*;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("ek-shread-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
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

const READ_PFX: &str = "File CLI Routing: avoid raw shell cat/nl/head/tail/sed on workspace files — run ";

fn fixture(tag: &str) -> TempDir {
    let t = TempDir::new(tag);
    t.file("a.txt");
    t.file("b.txt");
    t.file("data.json");
    t.dir("sub");
    t.dir("other");
    t
}

fn cli(t: &TempDir, cmd: &str) -> Option<(String, String)> { detect_shell_fs_read(cmd, &t.0, &t.roots(), true) }
fn mcp(t: &TempDir, cmd: &str) -> Option<(String, String)> { detect_shell_fs_read(cmd, &t.0, &t.roots(), false) }
fn cli_reason(t: &TempDir, cmd: &str) -> String { cli(t, cmd).unwrap_or_else(|| panic!("no redirect for {cmd:?}")).1 }
fn p(t: &TempDir, rel: &str) -> String { t.0.join(rel).to_string_lossy().into_owned() }

#[test]
fn rejects_empty_command_or_roots() {
    let t = fixture("empty");
    assert!(cli(&t, "").is_none());
    assert!(detect_shell_fs_read("cat a.txt", &t.0, &[], true).is_none());
}

#[test]
fn plain_cat_suggests_ek_read_with_hint() {
    let t = fixture("cat");
    let (anchor, reason) = cli(&t, "cat a.txt").unwrap();
    assert_eq!(anchor, p(&t, "a.txt"));
    assert_eq!(reason, format!("{READ_PFX}`ek read a.txt` (or add --outline, :start-end, :-N, or -g '<pat>')."));
    assert!(cli_reason(&t, "/bin/cat a.txt").contains("ek read a.txt"), "path-qualified command");
    assert!(cli_reason(&t, "nl a.txt b.txt").contains("`ek read a.txt b.txt`"));
}

#[test]
fn head_tail_sed_become_line_slices() {
    let t = fixture("slice");
    assert!(cli_reason(&t, "head -n 5 a.txt").contains("`ek read a.txt:1-5`."));
    assert!(cli_reason(&t, "tail -n 7 a.txt").contains("`ek read a.txt:-7`"));
    assert!(cli_reason(&t, "tail -n +3 a.txt").contains("`ek read a.txt:3-`"));
    assert!(cli_reason(&t, "sed -n 2,4p a.txt").contains("`ek read a.txt:2-4`"));
}

#[test]
fn pipe_stages_fold_into_options() {
    let t = fixture("pipe");
    assert!(cli_reason(&t, "cat a.txt | grep foo").contains("`ek read a.txt -g foo`."));
    assert!(cli_reason(&t, "cat a.txt | grep -F 'a.b' -C 2").contains(r"-g 'a\.b' -C 2"));
    assert!(cli_reason(&t, "cat data.json | jq -r .a.b").contains("--json-path a.b"));
    assert!(cli_reason(&t, "cat a.txt | head -n 3").contains("ek read a.txt:1-3"));
    assert!(cli_reason(&t, "cat a.txt | tail -4").contains("ek read a.txt:-4"));
    assert!(cli_reason(&t, "cat a.txt | sed -n 1,2p").contains("ek read a.txt:1-2"));
    assert!(cli_reason(&t, "head -n 50 a.txt | grep x").contains("ek read a.txt:1-50 -g x"));
}

#[test]
fn pipe_stage_rejections() {
    let t = fixture("piperej");
    for cmd in [
        "cat a.txt | grep -l foo",
        "cat a.txt | grep foo b.txt",
        "cat a.txt | grep x | grep y",
        "cat a.txt | grep -v x",
        "cat a.txt | grep x | jq .a",
        "cat a.txt | jq '.a | .b'",
        "cat a.txt | grep x | head -n 2",
        "cat a.txt | wc -l",
        "wc a.txt | grep x",
        "cat a.txt | tail -f",
        "cat a.txt |",
        "cat a.txt | grep 'x",
    ] {
        assert!(cli(&t, cmd).is_none(), "{cmd:?}");
    }
}

#[test]
fn mcp_mode_read_redirects() {
    let t = fixture("mcpread");
    let (_, r) = mcp(&t, "cat a.txt").unwrap();
    assert!(r.starts_with("File MCP Pilot: avoid shell cat/nl/head/tail/sed"), "{r}");
    assert!(r.contains(r#"ToolName='read', Arguments={"file":"a.txt"})"#), "{r}");
    assert!(r.contains(r#"(use "outline": true"#));
    let (_, r) = mcp(&t, "sed -n 3,9p a.txt").unwrap();
    assert!(r.contains(r#""end_line":9"#) && r.contains(r#""start_line":3"#), "{r}");
    assert!(!r.contains("outline"));
    let (_, r) = mcp(&t, "cat a.txt b.txt").unwrap();
    assert!(r.contains(r#""files":["a.txt","b.txt"]"#), "{r}");
}

#[test]
fn ls_redirects() {
    let t = fixture("ls");
    let (anchor, r) = cli(&t, "ls").unwrap();
    assert_eq!(anchor, t.0.to_string_lossy());
    assert_eq!(r, "File CLI Routing: avoid raw shell ls on workspace directories — run `ek ls .`.");
    assert!(cli_reason(&t, "ls -la sub").contains("`ek ls sub`"));
    assert!(cli_reason(&t, "ls sub | grep foo").contains("`ek ls sub -g foo`"));
    assert!(cli_reason(&t, "ls sub | head -n 5").contains("`ek ls sub -s 1 -e 5`"));
    assert!(cli(&t, "ls sub | tail -3").is_none(), "tail cannot map onto ek ls");
    assert!(cli(&t, "ls sub | jq .a").is_none());
    assert!(cli(&t, "ls sub other | grep x").is_none(), "pipeline needs exactly one dir");
    assert!(cli(&t, "ls -R").is_none());
    let (_, r) = mcp(&t, "ls sub | grep x").unwrap();
    assert!(r.contains(r#"ToolName='ls', Arguments={"dir":"sub","grep":"x"})"#), "{r}");
}

#[test]
fn chained_ls_commands_merge() {
    let t = fixture("lschain");
    assert!(cli_reason(&t, "ls sub; ls other").contains("`ek ls sub && ek ls other`"));
    let (_, r) = mcp(&t, "ls sub && ls other").unwrap();
    assert!(r.contains("(call in parallel for 2 dirs: sub, other)"), "{r}");
}

#[test]
fn chained_reads_batch_in_cli_mode() {
    let t = fixture("batch");
    assert_eq!(cli_reason(&t, "cat a.txt; cat b.txt"), format!("{READ_PFX}`ek read a.txt b.txt`."));
    assert!(cli_reason(&t, "head -n 3 a.txt && tail -n 2 b.txt").contains("`ek read a.txt:1-3 b.txt:-2`"));
    // duplicate single target: no batch, falls back to the first hit
    assert!(cli_reason(&t, "cat a.txt; cat a.txt").contains("(or add --outline"));
    // a grep-filtered hit cannot batch; falls back to a plain multi-file read
    let r = cli_reason(&t, "cat a.txt | grep x; cat b.txt");
    assert!(r.contains("`ek read a.txt b.txt` (or add --outline"), "{r}");
    let (_, r) = mcp(&t, "cat a.txt; cat b.txt").unwrap();
    assert!(r.contains(r#""files":["a.txt","b.txt"]"#), "{r}");
}

#[test]
fn mixed_chain_uses_first_hit_and_skips_echo() {
    let t = fixture("mixed");
    assert!(cli_reason(&t, "cat a.txt; ls sub").contains("ek read a.txt"));
    let (anchor, _) = cli(&t, "echo hi; printf x; cat b.txt").unwrap();
    assert_eq!(anchor, p(&t, "b.txt"));
    assert!(cli(&t, "ek read a.txt").is_none());
    assert!(cli(&t, "echo hi").is_none());
    assert!(cli(&t, "cat a.txt; vim b.txt").is_none(), "any unknown command rejects the chain");
}

#[test]
fn grep_redirects() {
    let t = fixture("grep");
    assert!(cli_reason(&t, "grep foo").contains("`ek grep foo .`"));
    let r = cli_reason(&t, "rg -g '*.rs' -C 2 -l -F 'a b' sub");
    assert!(r.contains("`ek grep 'a b' sub -g '*.rs' -C 2 -l -F`"), "{r}");
    let (anchor, r) = mcp(&t, "rg -g '*.rs' -C 2 -l -F foo sub").unwrap();
    assert_eq!(anchor, p(&t, "sub"));
    for frag in [r#""dir":"sub""#, r#""pattern":"foo""#, r#""glob":"*.rs""#, r#""context":2"#, r#""files_only":true"#, r#""fixed_strings":true"#] {
        assert!(r.contains(frag), "{frag} missing in {r}");
    }
    assert!(cli(&t, "grep foo a.txt b.txt").is_none());
    assert!(cli(&t, "grep foo /definitely/outside").is_none());
    assert!(cli(&t, "grep -v foo").is_none());
}

#[test]
fn rm_only_in_cli_mode_and_misc_rejections() {
    let t = fixture("rm");
    let (anchor, r) = cli(&t, "rm a.txt").unwrap();
    assert_eq!(anchor, p(&t, "a.txt"));
    assert!(r.contains("ek rm a.txt"), "{r}");
    assert!(mcp(&t, "rm a.txt").is_none());
    assert!(cli(&t, "cat").is_none());
    assert!(cli(&t, "cat /etc/hostname").is_none());
    assert!(cli(&t, "cat a.txt > out").is_none());
}

#[test]
fn helpers() {
    assert_eq!(cmd_base("/usr/bin/cat"), "cat");
    assert_eq!(cmd_base("cat"), "cat");
    let a = "a".to_string();
    let b = "b".to_string();
    assert_eq!(dedup_strings([&a, &b, &a].into_iter()), vec!["a".to_string(), "b".to_string()]);
    assert!(tokenize_stages(&["cat a".into(), "''".into()]).is_some());
    assert!(tokenize_stages(&["cat a".into(), "   ".into()]).is_none());
}
