use super::*;
use crate::tests::{EnvGuard, TempDir};
use serde_json::json;

/// HOME -> <td>/home (no USERPROFILE); cwd fixture dir -> <td>/proj.
fn setup(tag: &str) -> (EnvGuard, TempDir, PathBuf, PathBuf) {
    let td = TempDir::new(tag);
    let mut g = EnvGuard::new();
    g.set("HOME", td.join("home")).unset("USERPROFILE");
    let (cwd, home) = (td.mkdir("proj"), td.mkdir("home"));
    (g, td, cwd, home)
}

fn displays(c: &[(PathBuf, String)]) -> Vec<&str> {
    c.iter().map(|(_, d)| d.as_str()).collect()
}

fn displays_files(v: &[(String, PathBuf)]) -> Vec<&str> {
    v.iter().map(|(d, _)| d.as_str()).collect()
}

#[test]
fn rules_candidates_order_depends_on_runtime() {
    let (_g, _td, cwd, home) = setup("cands");
    let claude = rules_candidates(&cwd, Runtime::Claude);
    assert_eq!(displays(&claude), ["rules", ".claude/rules", ".agents/rules", "~/.claude/rules", "~/.gemini/rules"]);
    assert_eq!(claude[1].0, cwd.join(".claude/rules"));
    assert_eq!(claude[3].0, home.join(".claude/rules"));
    let agy = rules_candidates(&cwd, Runtime::Antigravity);
    assert_eq!(displays(&agy), ["rules", ".agents/rules", ".claude/rules", "~/.gemini/rules", "~/.claude/rules"]);
    assert_eq!(agy[3].0, home.join(".gemini/rules"));
}

#[test]
fn rules_candidates_without_home_fall_back_to_temp_dir() {
    let (mut g, _td, cwd, _home) = setup("cands-nohome");
    g.unset("HOME");
    let c = rules_candidates(&cwd, Runtime::Claude);
    assert_eq!(c[3].0, env::temp_dir().join(".claude/rules"));
}

#[test]
fn resolve_rules_path_prefers_earlier_candidates() {
    let (_g, td, cwd, _home) = setup("resolve");
    let f = "development-rules.md";
    assert_eq!(resolve_rules_path(f, &cwd, &cwd, Runtime::Claude), None);
    td.write("home/.gemini/rules/development-rules.md", "g");
    assert_eq!(resolve_rules_path(f, &cwd, &cwd, Runtime::Claude).as_deref(), Some("~/.gemini/rules/development-rules.md"));
    assert_eq!(resolve_rules_path(f, &cwd, &cwd, Runtime::Antigravity).as_deref(), Some("~/.gemini/rules/development-rules.md"));
    td.write("proj/.agents/rules/development-rules.md", "a");
    assert_eq!(resolve_rules_path(f, &cwd, &cwd, Runtime::Claude).as_deref(), Some(".agents/rules/development-rules.md"));
    td.write("proj/rules/development-rules.md", "r");
    assert_eq!(resolve_rules_path(f, &cwd, &cwd, Runtime::Antigravity).as_deref(), Some("rules/development-rules.md"));
}

#[test]
fn resolve_rules_path_checks_plugin_root_only_when_distinct() {
    let (_g, td, cwd, _home) = setup("resolve-plugin");
    let plugin = td.mkdir("plugin");
    td.write("plugin/rules/x.md", "p");
    assert_eq!(resolve_rules_path("x.md", &cwd, &plugin, Runtime::Claude).as_deref(), Some("plugin:rules/x.md"));
    assert_eq!(resolve_rules_path("x.md", &plugin, &plugin, Runtime::Claude).as_deref(), Some("rules/x.md"));
    assert_eq!(resolve_rules_path("x.md", &cwd, &cwd, Runtime::Claude), None);
}

#[test]
fn collect_rules_files_returns_sorted_md_from_first_nonempty_dir() {
    let (_g, td, cwd, _home) = setup("collect");
    assert!(collect_rules_files(&cwd, &cwd, Runtime::Claude).is_empty());
    td.write("proj/rules/notes.txt", "skip"); // dir with no .md -> keep looking
    td.write("proj/.claude/rules/b.md", "b");
    td.write("proj/.claude/rules/a.md", "a");
    td.write("proj/.agents/rules/z.md", "z");
    let got = collect_rules_files(&cwd, &cwd, Runtime::Claude);
    assert_eq!(
        got,
        vec![
            (".claude/rules/a.md".to_string(), cwd.join(".claude/rules/a.md")),
            (".claude/rules/b.md".to_string(), cwd.join(".claude/rules/b.md")),
        ]
    );
    let agy = collect_rules_files(&cwd, &cwd, Runtime::Antigravity);
    assert_eq!(displays_files(&agy), [".agents/rules/z.md"]);
}

#[test]
fn collect_rules_files_falls_back_to_home_then_plugin() {
    let (_g, td, cwd, _home) = setup("collect-fallback");
    let plugin = td.mkdir("plugin");
    td.write("plugin/rules/p.md", "p");
    assert_eq!(displays_files(&collect_rules_files(&cwd, &plugin, Runtime::Claude)), ["plugin:rules/p.md"]);
    td.write("home/.gemini/rules/g.md", "g");
    assert_eq!(displays_files(&collect_rules_files(&cwd, &plugin, Runtime::Claude)), ["~/.gemini/rules/g.md"]);
}

#[test]
fn resolve_skills_venv_finds_first_existing_interpreter() {
    let (_g, td, cwd, home) = setup("venv");
    let s = |p: PathBuf| Some(p.to_string_lossy().into_owned());
    assert_eq!(resolve_skills_venv(&cwd), None);
    td.write("home/.gemini/skills/.venv/bin/python3", "");
    assert_eq!(resolve_skills_venv(&cwd), s(home.join(".gemini/skills/.venv/bin/python3")));
    td.write("proj/.agents/skills/.venv/bin/python3", "");
    assert_eq!(resolve_skills_venv(&cwd), s(cwd.join(".agents/skills/.venv/bin/python3")));
    td.write("proj/skills/.venv/bin/python3", "");
    assert_eq!(resolve_skills_venv(&cwd), s(cwd.join("skills/.venv/bin/python3")));
}

#[test]
fn cmd_stdout_trims_success_and_rejects_failure() {
    assert_eq!(cmd_stdout("sh", &["-c", "echo '  hi  '"]).as_deref(), Some("hi"));
    assert_eq!(cmd_stdout("sh", &["-c", "echo out; exit 3"]), None);
    assert_eq!(cmd_stdout("ek-definitely-not-a-real-binary", &[]), None);
}

#[test]
fn timezone_name_is_resolved() {
    let tz = get_timezone_name();
    assert!(!tz.is_empty());
    assert!(!tz.contains("zoneinfo/"), "{tz}");
}

#[test]
fn total_mem_matches_proc_meminfo() {
    let mb = total_mem_mb();
    assert!(mb >= 1);
    let meminfo_kb = fs::read_to_string("/proc/meminfo").ok().and_then(|raw| {
        raw.lines().find_map(|l| l.strip_prefix("MemTotal:")).and_then(|r| r.split_whitespace().next()?.parse::<u64>().ok())
    });
    if let Some(kb) = meminfo_kb {
        assert_eq!(mb, (kb / 1024).max(1));
    }
}

#[test]
fn battery_status_is_macos_only() {
    if !cfg!(target_os = "macos") {
        assert_eq!(read_battery_status(), None);
    }
}

#[test]
fn session_section_reports_env_and_cwd() {
    let (mut g, _td, cwd, _home) = setup("session");
    g.set("USER", "unit-tester").set("LANG", "xx_XX.UTF-8");
    let lines = build_session_section(&cwd);
    let c = cwd.to_string_lossy();
    assert_eq!(lines[0], "## Session");
    assert!(lines[1].starts_with("- DateTime: "));
    assert!(lines.contains(&format!("- CWD: {c}")));
    assert!(lines.contains(&format!("- Working directory: {c}")));
    assert!(lines.contains(&"- User: unit-tester".to_string()));
    assert!(lines.contains(&"- Locale: xx_XX.UTF-8".to_string()));
    assert!(lines.iter().any(|l| l.starts_with("- Memory usage: 4MB/")));
    assert_eq!(lines.last().map(String::as_str), Some(""));
    g.unset("USER").unset("LANG");
    let lines = build_session_section(&cwd);
    assert!(lines.contains(&"- User: ".to_string()));
    assert!(lines.contains(&"- Locale: ".to_string()));
}

#[test]
fn reminder_context_minimal_config() {
    let (_g, _td, cwd, _home) = setup("ctx-min");
    let out = build_reminder_context(&cwd, &cwd, Runtime::Claude, &json!({}));
    let docs = cwd.join("docs").to_string_lossy().into_owned();
    assert!(!out.contains("## Language"));
    assert!(out.contains("## Session\n"));
    assert!(out.contains(&format!("- Markdown files are organized in: Docs -> \"{docs}\" directory")));
    assert!(!out.contains("Read and follow development rules"));
    assert!(!out.contains("Python scripts in skills/"));
    assert!(out.contains("## **[IMPORTANT] Consider Modularization:**"));
    assert!(out.ends_with("environment variables files, etc.\n"));
}

#[test]
fn reminder_context_language_and_docs_overrides() {
    let (_g, _td, cwd, _home) = setup("ctx-lang");
    let cfg = json!({"paths": {"docs": "  documentation/ "}, "locale": {"thinkingLanguage": "English", "responseLanguage": "Vietnamese"}});
    let out = build_reminder_context(&cwd, &cwd, Runtime::Claude, &cfg);
    assert!(out.starts_with("## Language\n- Thinking: Use English for reasoning (logic, precision).\n- Response: Respond in Vietnamese (natural, fluent).\n\n## Session"));
    assert!(out.contains(&format!("\"{}\"", cwd.join("documentation").to_string_lossy())));

    let cfg = json!({"paths": {"docs": "/"}, "locale": {"thinkingLanguage": "", "responseLanguage": "French"}});
    let out = build_reminder_context(&cwd, &cwd, Runtime::Claude, &cfg);
    assert!(out.starts_with("## Language\n- Response: Respond in French"));
    assert!(!out.contains("- Thinking:"));
    assert!(out.contains(&format!("\"{}\"", cwd.join("docs").to_string_lossy())), "empty docs path falls back to docs");

    let cfg = json!({"locale": {"thinkingLanguage": "German"}});
    let out = build_reminder_context(&cwd, &cwd, Runtime::Claude, &cfg);
    assert!(out.contains("- Thinking: Use German"));
    assert!(!out.contains("- Response:"));
}

#[test]
fn reminder_context_includes_rules_venv_and_rule_bodies() {
    let (_g, td, cwd, _home) = setup("ctx-rules");
    td.write("proj/.claude/rules/development-rules.md", "  DEV RULES BODY \n");
    td.write("proj/.claude/rules/other.md", "OTHER");
    td.write("proj/skills/.venv/bin/python3", "");
    let out = build_reminder_context(&cwd, &cwd, Runtime::Claude, &json!({}));
    assert!(out.contains("- Read and follow development rules: \".claude/rules/development-rules.md\""));
    let venv = cwd.join("skills/.venv/bin/python3").to_string_lossy().into_owned();
    assert!(out.contains(&format!("- Python scripts in skills/: Use `{venv}`")));
    assert!(out.contains("\n\n### .claude/rules/development-rules.md\nDEV RULES BODY\n\n### .claude/rules/other.md\nOTHER\n"));
}

#[test]
fn reminder_context_drops_plugin_rules_for_antigravity_only() {
    let (_g, td, cwd, _home) = setup("ctx-plugin");
    let plugin = td.mkdir("plugin");
    td.write("plugin/rules/plug.md", "PLUGIN BODY");
    let claude = build_reminder_context(&cwd, &plugin, Runtime::Claude, &json!({}));
    assert!(claude.contains("### plugin:rules/plug.md\nPLUGIN BODY"));
    let agy = build_reminder_context(&cwd, &plugin, Runtime::Antigravity, &json!({}));
    assert!(!agy.contains("PLUGIN BODY"));
    assert!(!agy.contains("plugin:rules/plug.md"));
}
