use regex::Regex;
use std::sync::OnceLock;

fn bash_regexes() -> &'static (Regex, Regex, Regex, Regex) {
    static RX: OnceLock<(Regex, Regex, Regex, Regex)> = OnceLock::new();
    RX.get_or_init(|| (
        Regex::new(r"APPROVED:\S+").unwrap(),
        Regex::new(r"\.env\S*").unwrap(),
        Regex::new(r"\w+=\S*\.env\S*").unwrap(),
        Regex::new(r"\$\([^)]*?(\.env\S*)[^)]*\)").unwrap(),
    ))
}

/// True when the command invokes the `ek` CLI (bare or via a path).
pub(super) fn is_ek_command(cmd: &str) -> bool {
    cmd.trim_start().starts_with("ek ") || cmd.contains("/ek ")
}

/// Candidate file paths referenced by a shell command line.
pub(super) fn command_paths(cmd: &str) -> Vec<String> {
    let (rx_app, rx_env, rx_assign, rx_subst) = bash_regexes();
    let approved: Vec<String> = rx_app.find_iter(cmd).map(|m| m.as_str().to_string()).collect();
    if !approved.is_empty() {
        return approved;
    }
    let mut paths: Vec<String> = rx_env.find_iter(cmd).map(|m| m.as_str().to_string()).collect();
    if is_ek_command(cmd) {
        paths.extend(cmd.split_whitespace().skip(2).filter(|t| !t.starts_with('-')).map(|t| t.split(':').next().unwrap_or(t).to_string()));
    }
    paths.extend(
        rx_assign.find_iter(cmd)
            .filter_map(|m| m.as_str().split_once('=').map(|(_, val)| val))
            .filter(|val| !val.is_empty())
            .map(String::from),
    );
    paths.extend(rx_subst.captures_iter(cmd).filter_map(|cap| cap.get(1)).map(|m| m.as_str().to_string()));
    paths
}

#[cfg(test)]
mod tests;
