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
fn glob_regex_translates_stars_and_escapes() {
    let deep = glob_regex("src/**").unwrap();
    assert!(deep.is_match("src/a/b/c.tsx"));
    assert!(!deep.is_match("lib/a.tsx"));
    let single = glob_regex("*.rs").unwrap();
    assert!(single.is_match("main.rs"));
    assert!(!single.is_match("src/main.rs"), "single star must not cross '/'");
    let lit = glob_regex("a.b").unwrap();
    assert!(lit.is_match("a.b"));
    assert!(!lit.is_match("axb"), "dot is escaped");
    assert_eq!(glob_regex("").unwrap().as_str(), "^$");
}
