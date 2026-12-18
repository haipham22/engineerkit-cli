use super::*;

fn v(items: &[&str]) -> Vec<String> { items.iter().map(|s| s.to_string()).collect() }

#[test]
fn shlex_splits_on_whitespace() {
    assert_eq!(shlex_split("a  b\tc"), Some(v(&["a", "b", "c"])));
    assert_eq!(shlex_split(""), Some(vec![]));
    assert_eq!(shlex_split("   "), Some(vec![]));
}

#[test]
fn shlex_handles_quotes_and_escapes() {
    assert_eq!(shlex_split(r#"'a b' "c d""#), Some(v(&["a b", "c d"])));
    assert_eq!(shlex_split(r"a\ b"), Some(v(&["a b"])));
    assert_eq!(shlex_split(r#""a\"b""#), Some(v(&["a\"b"])));
    assert_eq!(shlex_split(r#"'it'"s""#), Some(v(&["its"])));
    assert_eq!(shlex_split(r"'a\b'"), Some(v(&[r"a\b"])), "no escapes inside single quotes");
    assert_eq!(shlex_split("'' x"), Some(v(&["", "x"])), "empty quoted word is kept");
}

#[test]
fn shlex_rejects_unterminated_input() {
    assert_eq!(shlex_split("'abc"), None);
    assert_eq!(shlex_split("\"abc"), None);
    assert_eq!(shlex_split("abc\\"), None);
}

#[test]
fn split_pipes_and_chains() {
    assert_eq!(split_chain_and_pipes("cat a | grep x"), Some(vec![v(&["cat a", "grep x"])]));
    assert_eq!(split_chain_and_pipes("a; b && c | d"), Some(vec![v(&["a"]), v(&["b"]), v(&["c", "d"])]));
    assert_eq!(split_chain_and_pipes("echo 'a|b;c'"), Some(vec![v(&["echo 'a|b;c'"])]));
    assert_eq!(split_chain_and_pipes(r#"echo "a|b""#), Some(vec![v(&[r#"echo "a|b""#])]));
    assert_eq!(split_chain_and_pipes(r"echo a\|b"), Some(vec![v(&[r"echo a\|b"])]));
    assert_eq!(split_chain_and_pipes("echo '$(x)'"), Some(vec![v(&["echo '$(x)'"])]));
    assert_eq!(split_chain_and_pipes("echo $HOME"), Some(vec![v(&["echo $HOME"])]));
}

#[test]
fn split_rejects_unsafe_operators() {
    for cmd in ["a || b", "a > f", "a < f", "a\nb", "a & b", "echo `x`", "echo $(x)", "echo \"$(x)\"", "a 2>&1"] {
        assert_eq!(split_chain_and_pipes(cmd), None, "{cmd:?}");
    }
}

#[test]
fn split_rejects_bad_shapes() {
    assert_eq!(split_chain_and_pipes("a |"), None, "empty stage");
    assert_eq!(split_chain_and_pipes("a; "), None, "trailing empty chain");
    assert_eq!(split_chain_and_pipes(""), None);
    assert_eq!(split_chain_and_pipes("a|b|c|d"), None, "more than 3 stages");
    assert_eq!(split_chain_and_pipes("a;b;c;d;e;f;g"), None, "more than 6 chains");
    assert!(split_chain_and_pipes("a;b;c;d;e;f").is_some());
    assert_eq!(split_chain_and_pipes("echo 'x"), None);
    assert_eq!(split_chain_and_pipes("echo \"x"), None);
    assert_eq!(split_chain_and_pipes("echo x\\"), None);
}
