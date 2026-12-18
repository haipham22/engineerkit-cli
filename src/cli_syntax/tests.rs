use super::*;

fn chars(s: &str) -> Vec<char> { s.chars().collect() }

#[test]
fn ident_classes() {
    assert!(is_ident_start('a') && is_ident_start('_') && !is_ident_start('1') && !is_ident_start('-'));
    assert!(is_ident_cont('1') && is_ident_cont('-') && !is_ident_cont('.'));
}

#[test]
fn comment_detection() {
    assert!(is_comment_start(&chars("# x"), 0));
    assert!(is_comment_start(&chars("a #"), 2));
    assert!(!is_comment_start(&chars("a#"), 1));
    assert!(is_comment_start(&chars("//"), 0));
    assert!(!is_comment_start(&chars("/x"), 0));
    assert!(!is_comment_start(&chars("/"), 0));
    assert!(!is_comment_start(&chars("x"), 0));
}

#[test]
fn scan_string_honors_escapes_and_unterminated() {
    let c = chars(r#""a\"b" rest"#);
    assert_eq!(scan_string(&c, 0), 6);
    let c = chars("'abc");
    assert_eq!(scan_string(&c, 0), 4);
    let c = chars(r"'a\");
    assert_eq!(scan_string(&c, 0), 3);
}

#[test]
fn scan_while_stops_at_predicate() {
    assert_eq!(scan_while(&chars("123ab"), 0, |c| c.is_ascii_digit()), 3);
    assert_eq!(scan_while(&chars("12"), 0, |c| c.is_ascii_digit()), 2);
}

#[test]
fn push_token_kinds() {
    let mut out = String::new();
    assert_eq!(push_token(&chars("'s' x"), 0, &mut out), 3);
    assert_eq!(out, format!("{FG_STRING}'s'{FG_TEXT}"));
    let mut out = String::new();
    assert_eq!(push_token(&chars("fn x"), 0, &mut out), 2);
    assert_eq!(out, format!("{FG_KW}fn{FG_TEXT}"));
    let mut out = String::new();
    assert_eq!(push_token(&chars("foo_1("), 0, &mut out), 5);
    assert_eq!(out, "foo_1");
    let mut out = String::new();
    assert_eq!(push_token(&chars("3.14f;"), 0, &mut out), 5);
    assert_eq!(out, format!("{FG_NUM}3.14f{FG_TEXT}"));
    let mut out = String::new();
    assert_eq!(push_token(&chars("{"), 0, &mut out), 1);
    assert_eq!(out, "{");
}

#[test]
fn leading_key_detection() {
    let mut out = String::new();
    assert_eq!(push_leading_key(&chars("  - name: x"), &mut out), 9);
    assert_eq!(out, format!("  {FG_PUNCT}- {FG_TEXT}{FG_KEY}name{FG_PUNCT}:{FG_TEXT}"));
    let mut out = String::new();
    assert_eq!(push_leading_key(&chars("a.b-c:"), &mut out), 6);
    assert!(out.contains(&format!("{FG_KEY}a.b-c")));
    for (line, idx) in [("key:value", 0), ("\"q\": 1", 0), ("   ", 3), ("-x", 0), ("fn main()", 0)] {
        let mut out = String::new();
        assert_eq!(push_leading_key(&chars(line), &mut out), idx, "{line:?}");
        assert!(!out.contains(FG_KEY));
    }
}

#[test]
fn highlight_code_fg_respects_color_setting() {
    let _g = crate::TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let saved = std::env::var_os("EK_COLOR");
    std::env::set_var("EK_COLOR", "0");
    let plain = highlight_code_fg("let x = 1;");
    let colored_off = crate::cli_style::use_color();
    std::env::set_var("EK_COLOR", "1");
    let colored = crate::cli_style::use_color();
    let key_line = highlight_code_fg("  key: 1 # c");
    let code_line = highlight_code_fg("let s = \"a\" // done");
    let empty = highlight_code_fg("");
    match saved { Some(v) => std::env::set_var("EK_COLOR", v), None => std::env::remove_var("EK_COLOR") }
    assert_eq!(empty, "");
    if !colored {
        // a process-wide --no-color override from another test wins over EK_COLOR
        assert_eq!(key_line, "  key: 1 # c");
        return;
    }
    if !colored_off { assert_eq!(plain, "let x = 1;", "EK_COLOR=0 disables highlighting"); }
    assert_eq!(key_line, format!("{FG_TEXT}  {FG_KEY}key{FG_PUNCT}:{FG_TEXT} {FG_NUM}1{FG_TEXT} {FG_COMMENT}# c"));
    assert_eq!(code_line, format!("{FG_TEXT}{FG_KW}let{FG_TEXT} s = {FG_STRING}\"a\"{FG_TEXT} {FG_COMMENT}// done"));
    assert!(!code_line.contains("\x1b[0m"), "never resets background");
}
