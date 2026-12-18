use crate::adapter::Runtime;
use regex::Regex;
use serde_json::Value;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn rules_candidates(cwd: &Path, runtime: Runtime) -> Vec<(PathBuf, String)> {
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(env::temp_dir);
    let (a1, a2) = if runtime == Runtime::Antigravity { (".agents/rules", ".claude/rules") } else { (".claude/rules", ".agents/rules") };
    let (g1, g2) = if runtime == Runtime::Antigravity { (".gemini/rules", ".claude/rules") } else { (".claude/rules", ".gemini/rules") };
    vec![
        (cwd.join("rules"), "rules".into()),
        (cwd.join(a1), a1.into()),
        (cwd.join(a2), a2.into()),
        (home.join(g1), format!("~/{g1}")),
        (home.join(g2), format!("~/{g2}")),
    ]
}

pub fn resolve_rules_path(filename: &str, cwd: &Path, plugin_root: &Path, runtime: Runtime) -> Option<String> {
    let mut cands = rules_candidates(cwd, runtime);
    if plugin_root != cwd {
        cands.push((plugin_root.join("rules"), "plugin:rules".into()));
    }
    for (dir, disp) in cands {
        if dir.join(filename).exists() {
            return Some(format!("{disp}/{filename}"));
        }
    }
    None
}

pub fn collect_rules_files(cwd: &Path, plugin_root: &Path, runtime: Runtime) -> Vec<(String, PathBuf)> {
    let mut dirs = rules_candidates(cwd, runtime);
    if plugin_root != cwd {
        dirs.push((plugin_root.join("rules"), "plugin:rules".into()));
    }
    for (dir, disp) in dirs {
        if !dir.is_dir() {
            continue;
        }
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        let mut names: Vec<String> = rd
            .filter_map(|e| e.ok())
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.ends_with(".md"))
            .collect();
        names.sort();
        if !names.is_empty() {
            return names.into_iter().map(|n| (format!("{disp}/{n}"), dir.join(n))).collect();
        }
    }
    Vec::new()
}

pub fn resolve_skills_venv(cwd: &Path) -> Option<String> {
    let home = env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(env::temp_dir);
    let cands = [
        cwd.join("skills/.venv/bin/python3"),
        cwd.join(".claude/skills/.venv/bin/python3"),
        cwd.join(".agents/skills/.venv/bin/python3"),
        home.join(".claude/skills/.venv/bin/python3"),
        home.join(".gemini/skills/.venv/bin/python3"),
    ];
    cands.into_iter().find(|p| p.exists()).map(|p| p.to_string_lossy().into_owned())
}

fn cmd_stdout(prog: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(prog).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn get_timezone_name() -> String {
    if let Ok(real) = fs::canonicalize("/etc/localtime").or_else(|_| fs::read_link("/etc/localtime")) {
        let s = real.to_string_lossy();
        if let Some((_, tz)) = s.split_once("zoneinfo/") {
            return tz.to_string();
        }
    }
    cmd_stdout("date", &["+%Z"]).unwrap_or_else(|| "UTC".into())
}

fn total_mem_mb() -> u64 {
    if cfg!(target_os = "macos") {
        if let Some(b) = cmd_stdout("sysctl", &["-n", "hw.memsize"]).and_then(|s| s.parse::<u64>().ok()) {
            return (b / 1024 / 1024).max(1);
        }
    } else if let Ok(raw) = fs::read_to_string("/proc/meminfo") {
        for line in raw.lines() {
            if let Some(rest) = line.strip_prefix("MemTotal:") {
                if let Some(kb) = rest.split_whitespace().next().and_then(|s| s.parse::<u64>().ok()) {
                    return (kb / 1024).max(1);
                }
            }
        }
    }
    16384
}

fn read_battery_status() -> Option<String> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let out = cmd_stdout("pmset", &["-g", "batt"])?;
    let rx = Regex::new(r"(\d+)%").ok()?;
    let pct = rx.captures(&out)?.get(1)?.as_str();
    let charging = out.contains("AC Power") && !out.to_ascii_lowercase().contains("discharg");
    Some(format!("{pct}% ({})", if charging { "charging" } else { "on battery" }))
}

fn build_session_section(cwd: &Path) -> Vec<String> {
    let now_text = cmd_stdout("date", &["+%m/%d/%Y, %I:%M:%S %p"]).unwrap_or_default();
    let cwd_str = cwd.to_string_lossy();
    let os_name = if cfg!(target_os = "macos") { "darwin" } else { env::consts::OS };
    let user = env::var_os("USER").map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let locale = env::var_os("LANG").map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let total_mb = total_mem_mb();
    let rss_mb = 4u64;
    let pct = (rss_mb * 100) / total_mb.max(1);
    let mut lines = vec![
        "## Session".into(),
        format!("- DateTime: {now_text}"),
        format!("- CWD: {cwd_str}"),
        format!("- Timezone: {}", get_timezone_name()),
        format!("- Working directory: {cwd_str}"),
        format!("- OS: {os_name}"),
        format!("- User: {user}"),
        format!("- Locale: {locale}"),
        format!("- Memory usage: {rss_mb}MB/{total_mb}MB ({pct}%)"),
        "- CPU usage: 0% user / 0% system".into(),
    ];
    if let Some(batt) = read_battery_status() {
        lines.push(format!("- Battery: {batt}"));
    }
    lines.extend([
        "- Spawning multiple subagents can cause performance issues, spawn and delegate tasks intelligently based on the available system resources.".into(),
        "- Remember that each subagent only has 200K tokens in context window, spawn and delegate tasks intelligently to make sure their context windows don't get bloated.".into(),
        "- IMPORTANT: Include these environment information when prompting subagents to perform tasks.".into(),
        String::new(),
    ]);
    lines
}

pub fn build_reminder_context(cwd: &Path, plugin_root: &Path, runtime: Runtime, cfg: &Value) -> String {
    let dev_rules = resolve_rules_path("development-rules.md", cwd, plugin_root, runtime);
    let skills_venv = resolve_skills_venv(cwd);
    let docs_rel = cfg.get("paths").and_then(|p| p.get("docs")).and_then(Value::as_str)
        .map(|s| s.trim().trim_end_matches(['/', '\\'])).filter(|s| !s.is_empty()).unwrap_or("docs");
    let docs_abs = cwd.join(docs_rel).to_string_lossy().into_owned();
    let mut lines = Vec::new();
    let loc = cfg.get("locale");
    let thinking = loc.and_then(|l| l.get("thinkingLanguage")).and_then(Value::as_str).filter(|s| !s.is_empty());
    let response = loc.and_then(|l| l.get("responseLanguage")).and_then(Value::as_str).filter(|s| !s.is_empty());
    if thinking.is_some() || response.is_some() {
        lines.push("## Language".into());
        if let Some(t) = thinking { lines.push(format!("- Thinking: Use {t} for reasoning (logic, precision).")); }
        if let Some(r) = response { lines.push(format!("- Response: Respond in {r} (natural, fluent).")); }
        lines.push(String::new());
    }
    lines.extend(build_session_section(cwd));
    lines.push("## Rules".into());
    if let Some(dr) = dev_rules { lines.push(format!("- Read and follow development rules: \"{dr}\"")); }
    lines.push(format!("- Markdown files are organized in: Docs -> \"{docs_abs}\" directory"));
    lines.push(format!("- **IMPORTANT:** DO NOT create markdown files outside of \"{docs_abs}\" UNLESS the user explicitly requests it."));
    if let Some(sv) = skills_venv { lines.push(format!("- Python scripts in skills/: Use `{sv}`")); }
    lines.extend([
        "- When skills' scripts are failed to execute, always fix them and run again, repeat until success.".into(),
        "- Follow **YAGNI (You Aren't Gonna Need It) - KISS (Keep It Simple, Stupid) - DRY (Don't Repeat Yourself)** principles".into(),
        "- Sacrifice grammar for the sake of concision when writing reports.".into(),
        "- In reports, list any unresolved questions at the end, if any.".into(),
        "- IMPORTANT: Ensure token consumption efficiency while maintaining high quality.".into(),
    ]);
    let mut rules_files = collect_rules_files(cwd, plugin_root, runtime);
    if runtime == Runtime::Antigravity {
        rules_files.retain(|(disp, _)| !disp.starts_with("plugin:rules/"));
    }
    for (disp, path) in rules_files {
        if let Ok(body) = fs::read_to_string(&path) {
            lines.extend([String::new(), format!("### {disp}"), body.trim().to_string()]);
        }
    }
    lines.extend([
        String::new(),
        "## **[IMPORTANT] Consider Modularization:**".into(),
        "- Check existing modules before creating new".into(),
        "- Analyze logical separation boundaries (functions, classes, concerns)".into(),
        "- Prefer kebab-case for JS/TS/Python/shell; respect language conventions (C#/Java use PascalCase, Go/Rust use snake_case)".into(),
        "- Comments: only WHY non-obvious (edge case, BUG/CR or decision `D<n>` reference), max 1 line \u{2014} no narration, history, or restating what the code says".into(),
        "- After modularization, continue with main task".into(),
        "- When not to modularize: Markdown files, plain text files, bash scripts, configuration files, environment variables files, etc.".into(),
        String::new(),
    ]);
    lines.join("\n")
}

#[cfg(test)]
mod tests;
