use super::*;

fn scope(name: &str, src: &str, line: usize) -> Option<(String, usize, usize)> {
    scopes_for_file(name, src, &[line]).expect("supported")[0].clone().map(|s| (s.path, s.start, s.end))
}

const PY: &str = "import x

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
fn python_overloads_keep_distinct_ranges() {
    assert_eq!(scope("a.py", PY, 5), Some(("Api/get".into(), 4, 5)));
    assert_eq!(scope("a.py", PY, 8), Some(("Api/get".into(), 7, 8)));
}

#[test]
fn python_nested_and_module_level() {
    assert_eq!(scope("a.py", PY, 1), None);
    assert_eq!(scope("a.py", PY, 12).unwrap().0, "top/inner");
    assert_eq!(scope("a.py", PY, 13).unwrap().0, "top");
}

#[test]
fn java_overloads_split_by_start_line() {
    let src = "class PetApi {\n  Pet getPet(int id) {\n    return find(id);\n  }\n  Pet getPet(String name) {\n    return byName(name);\n  }\n}\n";
    assert_eq!(scope("PetApi.java", src, 3), Some(("PetApi/getPet".into(), 2, 4)));
    assert_eq!(scope("PetApi.java", src, 6), Some(("PetApi/getPet".into(), 5, 7)));
}

#[test]
fn typescript_methods_and_arrow_consts() {
    let src = "export class Svc {\n  load(id: string): number {\n    return 1;\n  }\n}\nconst handler = async () => {\n  return 2;\n};\nconst limit = 3;\n";
    assert_eq!(scope("svc.ts", src, 3), Some(("Svc/load".into(), 2, 4)));
    assert_eq!(scope("svc.ts", src, 7), Some(("handler".into(), 6, 8)));
    assert_eq!(scope("svc.ts", src, 9), None);
    assert_eq!(scope("view.tsx", "function View() {\n  return <div />;\n}\n", 2).unwrap().0, "View");
}

#[test]
fn javascript_function_and_class() {
    let src = "class A {\n  run() {\n    go();\n  }\n}\nfunction b() {\n  stop();\n}\n";
    assert_eq!(scope("a.js", src, 3).unwrap().0, "A/run");
    assert_eq!(scope("a.mjs", src, 7).unwrap().0, "b");
}

#[test]
fn go_methods_and_funcs() {
    let src = "package p\n\nfunc (s *Srv) Serve() {\n\tlisten()\n}\n\nfunc main() {\n\trun()\n}\n";
    assert_eq!(scope("srv.go", src, 4), Some(("Serve".into(), 3, 5)));
    assert_eq!(scope("srv.go", src, 8).unwrap().0, "main");
}

#[test]
fn rust_impl_methods() {
    let src = "struct S;\nimpl S {\n    fn new() -> Self {\n        S\n    }\n}\n";
    assert_eq!(scope("s.rs", src, 4), Some(("S/new".into(), 3, 5)));
}

#[test]
fn unsupported_extension_is_none() {
    assert!(scopes_for_file("notes.txt", "x", &[1]).is_none());
    assert!(scopes_for_file("Makefile", "x", &[1]).is_none());
}

#[test]
fn detects_syntax_errors() {
    assert_eq!(has_syntax_error("a.py", PY), Some(false));
    assert_eq!(has_syntax_error("a.py", "def f(:\n    pass\n"), Some(true));
    assert_eq!(has_syntax_error("a.ts", "const x = ;\n"), Some(true));
    assert_eq!(has_syntax_error("a.txt", "x"), None);
}

#[test]
fn typescript_overload_signatures_stay_apart() {
    let src = "class Pets {\n  getPet(id: number): Pet;\n  getPet(name: string): Pet;\n  getPet(x: any): Pet {\n    return find(x);\n  }\n}\n";
    assert_eq!(scope("pets.ts", src, 2), Some(("Pets/getPet".into(), 2, 2)));
    assert_eq!(scope("pets.ts", src, 3), Some(("Pets/getPet".into(), 3, 3)));
    assert_eq!(scope("pets.ts", src, 5), Some(("Pets/getPet".into(), 4, 6)));
}

#[test]
fn find_defs_matches_suffix_and_start_line() {
    let src = "class PetApi {\n  Pet getPet(int id) {\n    return find(id);\n  }\n  Pet getPet(String name) {\n    return byName(name);\n  }\n}\n";
    let starts = |q: &str| find_defs("PetApi.java", src, q).unwrap().iter().map(|s| s.start).collect::<Vec<_>>();
    assert_eq!(starts("getPet"), vec![2, 5]);
    assert_eq!(starts("PetApi/getPet@5"), vec![5]);
    assert_eq!(starts("PetApi"), vec![1]);
    assert!(starts("etPet").is_empty());
    assert!(find_defs("a.txt", "x", "x").is_none());
}
