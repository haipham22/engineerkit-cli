use super::*;

#[test]
fn percent_decode_handles_valid_and_invalid_escapes() {
    assert_eq!(percent_decode("%2Eenv"), ".env");
    assert_eq!(percent_decode("a%2fb"), "a/b");
    assert_eq!(percent_decode("%zz%"), "%zz%");
    assert_eq!(percent_decode("x%2"), "x%2");
    assert_eq!(percent_decode("plain"), "plain");
}

#[test]
fn safe_template_files() {
    assert!(is_safe_file("cfg/.env.example"));
    assert!(is_safe_file(".ENV.SAMPLE"));
    assert!(is_safe_file("x/secrets.yml.template"));
    assert!(!is_safe_file(".env"));
}

#[test]
fn privacy_sensitive_paths() {
    for p in [".env", ".env.local", "app/prod.env", "a/.env.dev", "Credentials.json", "secrets.yaml", "secret.yml",
              "tls/server.pem", "my.key", "~/.ssh/id_rsa.pub", "id_ed25519", "APPROVED:.env", "%2Eenv", "dir\\.env", ".ENV", "secrets.toml", "secrets.json",
              "secrets.local.toml", "secrets.conf", "secrets.toml.bak", "credentials.md", ".credentials.md", "credentials/prod.md.json",
              "id_ecdsa", "keys/id_dsa", "id_ecdsa_sk", "my_id_ecdsa", "secrets.example.bak", "credentials/a.example.json", ".env.example.local",
              "secrets.sh", "cfg/secret.sql", "secrets.prod.csv", "secrets.config", "secrets.jsonc", "secrets.hcl", "secrets.toml.backup", "secrets.d/a.conf", "x/secrets.d/b"] {
        assert!(is_privacy_sensitive(p), "{p}");
    }
    for p in ["", "src/main.rs", ".env.example", "environment.ts", "keys.rs", "docs/credentials-guide.md", "notes-Credentials.md", "secrets.test.ts",
              "secrets.example.yaml", "secrets.prod.example.yaml", "x/Secrets.Schema.json", "credentials.sample.json", "valid_dsa.py",
              "rotate-secrets.sh", "secrets.example.sh", "scripts/create_secret.sql"] {
        assert!(!is_privacy_sensitive(p), "{p}");
    }
}

#[test]
fn approval_prefix() {
    assert!(has_approval_prefix("APPROVED:.env"));
    assert!(!has_approval_prefix(".env"));
    assert!(!has_approval_prefix("APPROVED: new.md"), "a name");
    assert!(is_privacy_sensitive("APPROVED: .env"));
}

#[test]
fn a_project_folder_named_credentials_service_is_not_a_secret() {
    let top = std::env::temp_dir().join(format!("ek-telling-{}", std::process::id()));
    for dir in ["credentials-service/.git", "credentials-service/src", "shop/.git", "shop/credentials-prod"] { std::fs::create_dir_all(top.join(dir)).unwrap(); }
    let at = |rel: &str| sensitive_target(&top.join(rel).to_string_lossy());
    assert_eq!(at("credentials-service/src/a.ts"), None);
    for rel in ["credentials-service/.env", "shop/credentials-prod/db.txt", "credentials-prod/db.txt"] { assert!(at(rel).is_some(), "{rel}"); }
    std::fs::remove_dir_all(&top).unwrap();
    for p in ["/x/credentials-service/.env", "/x/aws-credentials/prod.json", "/x/credentials/a.json", "../credentials"] { assert!(sensitive_target(p).is_some(), "{p}"); }
    let here = std::env::current_dir().unwrap().join("src/main.rs");
    assert_eq!(sensitive_target(&here.to_string_lossy()), None);
}
