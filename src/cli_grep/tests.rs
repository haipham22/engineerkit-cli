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
