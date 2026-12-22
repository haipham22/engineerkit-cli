use super::*;

const SRC: &str = "import x

class Api:
    def get(self, a):
        return a

    def get(self, a, b):
        return a + b

def top():
    def inner():
        pass
    return 1
";

#[test]
fn overloads_keep_distinct_ranges() {
    let s = enclosing_scopes(SRC, &[5, 8]);
    assert_eq!(s[0], Some(Scope { path: "Api/get".into(), start: 4, end: 5 }));
    assert_eq!(s[1], Some(Scope { path: "Api/get".into(), start: 7, end: 8 }));
}

#[test]
fn nested_and_module_level() {
    let s = enclosing_scopes(SRC, &[1, 12, 13]);
    assert_eq!(s[0], None);
    assert_eq!(s[1].as_ref().unwrap().path, "top/inner");
    assert_eq!(s[2].as_ref().unwrap().path, "top");
}

#[test]
fn detects_syntax_errors() {
    assert!(!has_syntax_error(SRC));
    assert!(has_syntax_error("def f(:\n    pass\n"));
}
