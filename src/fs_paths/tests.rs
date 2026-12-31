use super::*;

#[test]
fn archive_and_binary_extensions() {
    for p in ["a.tar.gz", "B.TAR.BZ2", "c.tar.xz", "d.zip", "e.JAR", "f.whl", "g.tgz"] {
        assert!(is_archive_path(p), "{p}");
    }
    assert!(!is_archive_path("a.gz"));
    assert!(!is_archive_path("notes.txt"));
    assert!(has_binary_ext("IMG.PNG"));
    assert!(has_binary_ext("font.woff2"));
    assert!(!has_binary_ext("main.rs"));
}

#[test]
fn globs_pick_files_as_ripgrep_does() {
    let files = ["a.ts", "a.test.ts", "notes.md", "src/c.ts", "src/x/d.ts", "[id].ts", "x-1.md"];
    for (glob, want) in [
        ("*.{ts,md}", &files[..]), ("{*.ts,*.md}", &files[..]), ("*.{ts,{md,rs}}", &files[..]),
        ("!*.md", &["a.ts", "a.test.ts", "src/c.ts", "src/x/d.ts", "[id].ts"]), ("[!a]*.md", &["notes.md", "x-1.md"]), ("x[-_][0-9].md", &["x-1.md"]),
        ("?.ts", &["a.ts", "src/c.ts", "src/x/d.ts"]), ("src/**/*.ts", &["src/c.ts", "src/x/d.ts"]), ("src/**", &["src/c.ts", "src/x/d.ts"]),
        ("src/*.ts", &["src/c.ts"]), ("/*.md", &["notes.md", "x-1.md"]), ("src/**c.ts", &["src/c.ts"]), (r"\[id\].ts", &["[id].ts"]), ("[]x]-1.md", &["x-1.md"]), ("a.t?", &["a.ts"]),
    ] {
        let g = Glob::new(glob).unwrap_or_else(|e| panic!("{e}"));
        let got: Vec<&str> = files.iter().copied().filter(|f| g.allows(f)).collect();
        assert_eq!(got, want, "{glob}");
    }
    for bad in ["*.{ts", "[a", "a}", "[z-a]"] { assert!(Glob::new(bad).unwrap_err().contains(bad), "{bad}"); }
}
