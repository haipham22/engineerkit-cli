use super::*;

#[test]
fn is_ek_command_detects_bare_and_path_invocations() {
    assert!(is_ek_command("ek read a"));
    assert!(is_ek_command("   ek ls"));
    assert!(is_ek_command("/usr/local/bin/ek read .env"));
    assert!(!is_ek_command("cat ek"));
    assert!(!is_ek_command("ekx read"));
}

#[test]
fn command_paths_approved_short_circuits() {
    assert_eq!(command_paths("cat APPROVED:.env APPROVED:a.pem .env"), vec!["APPROVED:.env", "APPROVED:a.pem"]);
}

#[test]
fn command_paths_env_references() {
    assert_eq!(command_paths("cat .env.local"), vec![".env.local"]);
    assert_eq!(command_paths("ls src"), Vec::<String>::new());
}

#[test]
fn command_paths_ek_arguments() {
    assert_eq!(command_paths("ek read secrets.yml:1-20 -n --outline creds.pem"), vec!["secrets.yml", "creds.pem"]);
}

#[test]
fn command_paths_assignment_and_substitution() {
    assert_eq!(command_paths("FOO=config/.env node app.js"), vec![".env", "config/.env"]);
    assert_eq!(command_paths("echo $(cat .env)"), vec![".env)", ".env"]);
}
