use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let p = std::env::temp_dir().join(format!("ek-scoutmatch-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
        fs::create_dir_all(&p).unwrap();
        TempDir(fs::canonicalize(&p).unwrap())
    }
    fn write(&self, rel: &str, body: &str) -> PathBuf {
        let p = self.0.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, body).unwrap();
        p
    }
    fn dir(&self, rel: &str) -> PathBuf {
        let p = self.0.join(rel);
        fs::create_dir_all(&p).unwrap();
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
}

fn pats(items: &[&str]) -> Vec<String> { items.iter().map(|s| s.to_string()).collect() }

#[test]
fn split_glob_affixes_strips_double_star_ends() {
    assert_eq!(split_glob_affixes("**/a/**"), ("(?:.*/)?", "a", "(?:/.*)?"));
    assert_eq!(split_glob_affixes("a/b"), ("", "a/b", ""));
}

#[test]
fn push_glob_body_translates_wildcards() {
    let mut out = String::new();
    push_glob_body(&mut out, "a*b?c**/d**.e");
    assert_eq!(out, r"a[^/]*b[^/]c.*d.*\.e");
}

#[test]
fn glob_to_regex_handles_negation() {
    let (neg, rx) = glob_to_regex("!**/keep/**").unwrap();
    assert!(neg);
    assert!(rx.is_match("x/keep/y") && rx.is_match("keep"));
    let (neg, rx) = glob_to_regex("*.log").unwrap();
    assert!(!neg);
    assert!(rx.is_match("a.log") && !rx.is_match("d/a.log"));
}

#[test]
fn variants_for_bare_and_pathy_patterns() {
    assert_eq!(variants_for("node_modules"), pats(&["**/node_modules", "**/node_modules/**", "node_modules", "node_modules/**"]));
    assert_eq!(variants_for("!keep"), pats(&["!**/keep", "!**/keep/**"]));
    assert_eq!(variants_for("!a/b"), pats(&["!a/b"]));
    assert_eq!(variants_for("src/*.rs"), pats(&["src/*.rs"]));
}

#[test]
fn match_path_blocks_and_normalizes() {
    let c = compile_patterns(&pats(&["node_modules", "*.secret"]));
    assert_eq!(c.len(), 5);
    for p in ["node_modules", "node_modules/x.js", "a/node_modules/b", "./node_modules/x", "../../node_modules", "/abs/node_modules/x", r"a\node_modules\x", "  node_modules  "] {
        assert_eq!(match_path(&c, p).as_deref(), Some("node_modules"), "{p}");
    }
    assert_eq!(match_path(&c, "k.secret").as_deref(), Some("*.secret"));
    assert_eq!(match_path(&c, "dir/k.secret"), None, "single star does not cross dirs");
    assert_eq!(match_path(&c, "src/app.rs"), None);
    assert_eq!(match_path(&c, ""), None);
    assert_eq!(match_path(&c, "./"), None);
}

#[test]
fn negation_last_match_wins() {
    let c = compile_patterns(&pats(&["dist", "!dist/keep.js"]));
    assert_eq!(match_path(&c, "dist/keep.js"), None);
    assert_eq!(match_path(&c, "dist/other.js").as_deref(), Some("dist"));
    let c = compile_patterns(&pats(&["build", "!build"]));
    assert_eq!(match_path(&c, "build/x"), None);
}

#[test]
fn read_patterns_file_skips_comments_and_blanks() {
    let t = TempDir::new("read");
    let f = t.write("ign", "  foo  \n\n# comment\nbar/**\n");
    assert_eq!(read_patterns_file(&f), pats(&["foo", "bar/**"]));
    assert!(read_patterns_file(&t.0.join("missing")).is_empty());
}

#[test]
fn find_project_ekignore_walks_up_to_git_root() {
    let t = TempDir::new("find");
    let deep = t.dir("a/b");
    assert_eq!(find_project_ekignore(&deep), None, "no git root");
    t.dir(".git");
    assert_eq!(find_project_ekignore(&deep), None, "git root but no ekignore");
    let agents = t.write(".agents/.ekignore", "x");
    assert_eq!(find_project_ekignore(&deep), Some(agents));
    let claude = t.write(".claude/.ekignore", "y");
    assert_eq!(find_project_ekignore(&deep), Some(claude), ".claude wins over .agents");
}

#[test]
fn load_patterns_merges_global_and_project() {
    let t = TempDir::new("load");
    let plugin = t.dir("plugin");
    let proj = t.dir("proj");
    let expect_defaults: Vec<String> = DEFAULT_PATTERNS.iter().map(|s| s.to_string()).collect();
    assert_eq!(load_patterns(&plugin, &proj), expect_defaults);
    t.write("plugin/.ekignore", "foo\n# c\n");
    assert_eq!(load_patterns(&plugin, &proj), pats(&["foo"]));
    t.dir("proj/.git");
    t.write("proj/.claude/.ekignore", "bar\n");
    assert_eq!(load_patterns(&plugin, &proj), pats(&["foo", "bar"]));
    // global file is the project file: not added twice
    let proj_claude = proj.join(".claude");
    assert_eq!(load_patterns(&proj_claude, &proj), pats(&["bar"]));
}
