use super::*;
use serde_json::json;

#[test]
fn integrity_cfg_from_defaults_and_overrides() {
    let d = IntegrityCfg::from(&json!({}));
    assert!(!d.enforce);
    assert_eq!((d.max_uffd, d.dup_lines, d.dup_min_len), (2, 3, 12));
    assert!((d.cjk_max_ratio - 0.2).abs() < f64::EPSILON);
    let c = IntegrityCfg::from(&json!({"integrity": {"mode": "enforce", "max_uffd": 1, "dup_lines": 2, "dup_min_len": 3, "cjk_max_ratio": 0.5}}));
    assert!(c.enforce);
    assert_eq!((c.max_uffd, c.dup_lines, c.dup_min_len), (1, 2, 3));
    assert!((c.cjk_max_ratio - 0.5).abs() < f64::EPSILON);
    assert!(!IntegrityCfg::from(&json!({"integrity": {"mode": "bogus"}})).enforce, "unknown mode falls back to log-only");
}

#[test]
fn placeholder_zone_rules() {
    assert!(is_placeholder_zone("Docs/Readme.md"));
    assert!(is_placeholder_zone("a/plans/x.rs"));
    assert!(is_placeholder_zone("x.TMPL"));
    assert!(is_placeholder_zone("env.example"));
    assert!(is_placeholder_zone("src/email-template.html"));
    assert!(!is_placeholder_zone("src/main.rs"));
}

#[test]
fn line_rule_first_match_wins() {
    let ic = IntegrityCfg::from(&json!({}));
    assert_eq!(line_rule("x \u{FFFD}\u{FFFD} \u{c3}\u{a9}", &ic, false), Some("C1 replacement-char"));
    assert_eq!(line_rule("one \u{FFFD} only", &ic, false), None);
    assert_eq!(line_rule("\u{e2}\u{20ac} quote", &ic, false), Some("C2 mojibake"));
    assert_eq!(line_rule("_TO_FILL_", &ic, false), Some("C4 placeholder"));
    assert_eq!(line_rule("_TO_FILL_", &ic, true), None);
    assert_eq!(line_rule("fine", &ic, false), None);
}

#[test]
fn duplicate_findings_respects_min_len_and_run_length() {
    let ic = IntegrityCfg::from(&json!({}));
    let long = "this line is long enough".to_string();
    let lines = vec![long.clone(), long.clone(), long.clone(), long.clone(), "x".into(), "x".into(), "x".into()];
    let found = duplicate_findings(&lines, &ic);
    assert_eq!(found.len(), 2, "lines 3 and 4 extend the run; short lines ignored");
    assert!(found.iter().all(|(r, l)| *r == "C3 duplicate-block" && *l == long));
    assert!(duplicate_findings(&[], &ic).is_empty());
}

#[test]
fn mixed_script_finding_ratio() {
    let lines = vec!["no cjk here".to_string(), "abc \u{4e00} def ghi".to_string()];
    assert_eq!(mixed_script_finding(&lines, 0.2).as_deref(), Some("abc \u{4e00} def ghi"));
    let mostly_cjk = vec!["\u{4e00}\u{4e8c}\u{4e09}a".to_string()];
    assert_eq!(mixed_script_finding(&mostly_cjk, 0.2), None, "real CJK text is not flagged");
    assert_eq!(mixed_script_finding(&["only latin".to_string()], 0.2), None);
    assert_eq!(mixed_script_finding(&[], 0.2), None);
    assert!(is_cjk('\u{3400}') && is_cjk('\u{F900}') && !is_cjk('a'));
}
