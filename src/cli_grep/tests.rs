use super::*;
use crate::cli_style::set_color_override;

const SRC: &str = "class Api:\n    def get(self):\n        return 1\n\n    def get(self, a):\n        return a\n\nx = 1\n";

#[test]
fn scopes_split_overloads_and_skip_module_level() {
    set_color_override(false);
    let mut out = Vec::new();
    render_scopes("api.py", SRC, "api.py", &[2, 5, 7], &mut out);
    assert_eq!(out, vec!["  ↳ api.py:2-3 Api/get ← 3", "  ↳ api.py:5-6 Api/get ← 6"]);
}

#[test]
fn scopes_ignore_unsupported_languages() {
    let mut out = Vec::new();
    render_scopes("api.txt", SRC, "api.txt", &[2], &mut out);
    assert!(out.is_empty());
}

fn scan(args: &[&str]) -> Result<ScanTally, i32> {
    set_color_override(false);
    let dir = std::env::temp_dir().join(format!("ek-grep-max-{}-{:?}", std::process::id(), std::thread::current().id()));
    fs::create_dir_all(&dir).unwrap();
    for name in ["a.txt", "b.txt"] { fs::write(dir.join(name), "hit 1\nctx\nhit 2\n").unwrap(); }
    let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
    let result = parse_grep_args(&args).map(|o| {
        let (rx, mut t) = (Regex::new("hit").unwrap(), ScanTally::default());
        for name in ["a.txt", "b.txt"] { scan_file(&dir.join(name), name, &rx, &o, &mut t); }
        t
    });
    fs::remove_dir_all(&dir).unwrap();
    result
}

#[test]
fn max_count_limits_matches_across_files_but_counts_all() {
    let t = scan(&["hit", "-m", "3"]).unwrap();
    assert_eq!(t.out_lines, vec!["a.txt:1: hit 1", "a.txt:3: hit 2", "b.txt:1: hit 1"]);
    assert_eq!((t.shown, t.match_count, t.file_hits), (3, 4, 2));
}

#[test]
fn max_count_keeps_context_of_the_last_match() {
    let t = scan(&["hit", "-m", "1", "-C", "1"]).unwrap();
    assert_eq!(t.out_lines, vec!["a.txt:1: hit 1", "a.txt:2: ctx"]);
}

#[test]
fn max_count_limits_files_with_l_and_rejects_bad_values() {
    let t = scan(&["hit", "-l", "--max-count", "1"]).unwrap();
    assert_eq!((t.out_lines, t.match_count), (vec!["a.txt".to_string()], 2));
    assert_eq!(scan(&["hit", "-m", "0"]).err(), Some(2));
    assert_eq!(scan(&["hit", "-m", "src"]).err(), Some(2));
}

#[cfg(unix)]
#[test]
fn folder_search_skips_links_but_not_source_files_named_credentials() {
    let t = crate::tests::TempDir::new("grep-links");
    for name in ["out/a.txt", "in/b.txt", "in/credentials.ts", "in/credentials.json", "in/credentials-prod/db.txt", "in/credentials-prod/client.ts", "in/secrets.d/a.conf"] { t.write(name, "x"); }
    std::os::unix::fs::symlink("../out/a.txt", t.join("in/file.txt")).unwrap();
    std::os::unix::fs::symlink("../out", t.join("in/dir")).unwrap();
    std::os::unix::fs::symlink("in", t.join("top")).unwrap();
    for start in ["in", "top"] {
        let (base, mut found) = (t.join(start), Vec::new());
        let mut left_out = Vec::new();
        collect_search_files(&base, &base, None, &mut found, &mut left_out);
        let want = ["credentials-prod/db.txt", "credentials.json", "secrets.d/a.conf"].map(|n| display_full(&base.join(n)));
        assert_eq!(left_out, want, "named in the answer");
        let names: Vec<String> = found.iter().map(|p| display_rel(p, &base)).collect();
        assert_eq!(names, ["b.txt", "credentials-prod/client.ts", "credentials.ts"], "{start}");
    }
}
