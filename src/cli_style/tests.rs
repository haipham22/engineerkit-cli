use super::tests_support::TestEnv;
use super::*;

#[test]
fn fmt_bytes_scales_units() {
    assert_eq!(fmt_bytes(0), "0B");
    assert_eq!(fmt_bytes(1023), "1023B");
    assert_eq!(fmt_bytes(1024), "1.0KB");
    assert_eq!(fmt_bytes(1536), "1.5KB");
    assert_eq!(fmt_bytes(1024 * 1024), "1.0MB");
    assert_eq!(fmt_bytes(3 * 1024 * 1024 + 512 * 1024), "3.5MB");
}

#[test]
fn plain_helpers_without_color() {
    let _t = TestEnv::new("style-plain");
    assert!(!use_color());
    assert_eq!(paint(RED, "x"), "x");
    assert_eq!(badge(B_BLUE, "📖", "READ"), "READ");
    assert_eq!(gutter(7, 4), "   7:");
    assert_eq!(tip_line("hi"), "tip: hi");
    assert_eq!(sep_dot(), ", ");
}

#[test]
fn colored_helpers_with_color_override() {
    let _t = TestEnv::new("style-color");
    assert!(consume_display_flag("--color"));
    assert!(use_color());
    assert_eq!(paint(RED, "x"), format!("{RED}x{RESET}"));
    assert_eq!(badge(B_BLUE, "#", "READ"), format!("{B_BLUE}# READ   {RESET}"));
    assert_eq!(gutter(7, 3), format!("{DIM}  7│{RESET}"));
    assert_eq!(tip_line("hi"), format!("{YELLOW}  ↳ tip: hi{RESET}"));
    assert_eq!(sep_dot(), " · ");
    assert_eq!(fmt_path("a/b.rs"), format!("{DIM}a/{RESET}{BOLD}{CYAN}b.rs{RESET}"));
    assert!(consume_display_flag("--no-color"));
    assert!(!use_color());
}

#[test]
fn consume_display_flag_controls_diff_and_rejects_others() {
    let _t = TestEnv::new("style-flags");
    assert!(!use_diff());
    assert!(consume_display_flag("--diff"));
    assert!(use_diff());
    assert!(consume_display_flag("--no-diff"));
    assert!(!use_diff());
    assert!(!consume_display_flag("--colour"));
    assert!(!consume_display_flag("-d"));
}

#[test]
fn env_vars_drive_color_and_diff_when_no_override() {
    let mut t = TestEnv::new("style-env");
    t.set("EK_COLOR", "1");
    assert!(!use_color(), "forced-off override wins over EK_COLOR");
    // Back to "no override" (state 0) so env decides; TestEnv drop forces both off again.
    COLOR_OVERRIDE.store(0, Ordering::Relaxed);
    DIFF_OVERRIDE.store(0, Ordering::Relaxed);
    assert!(use_color());
    t.set("EK_COLOR", "off");
    assert!(!use_color());
    t.set("EK_COLOR", "garbage");
    t.set("NO_COLOR", "1");
    assert!(!use_color(), "NO_COLOR disables");
    t.set("NO_COLOR", "");
    assert!(!use_color(), "default is off");
    t.set("EK_DIFF", "yes-ish");
    assert!(!use_diff());
    t.set("EK_DIFF", "on");
    assert!(use_diff());
    assert_eq!(parse_bool_env("EK_COLOR"), None, "unrecognized value");
    for (v, want) in [("0", Some(false)), ("false", Some(false)), ("never", Some(false)), ("OFF", Some(false)),
                      ("1", Some(true)), (" TRUE ", Some(true)), ("always", Some(true)), ("on", Some(true)), ("maybe", None)] {
        t.set("EK_DIFF", v);
        assert_eq!(parse_bool_env("EK_DIFF"), want, "value {v:?}");
    }
    t.remove("EK_DIFF");
    assert_eq!(parse_bool_env("EK_DIFF"), None);
}

#[test]
fn fmt_path_shortens_directories() {
    let _t = TestEnv::new("style-path");
    assert_eq!(fmt_path("file.rs"), "file.rs");
    assert_eq!(fmt_path("./file.rs"), "file.rs");
    assert_eq!(fmt_path("src/file.rs"), "src/file.rs");
    assert_eq!(fmt_path("/a/b/c/d/file.rs"), "c/d/file.rs");
    assert_eq!(fmt_path("a\\b/c.rs"), "a/b/c.rs");
}
