use super::{
    redact_text, redact_text_with_config, RedactionConfig, RedactionFileConfig, RedactionKind,
};

#[test]
fn redacts_env_and_inline_shell_secrets() {
    let input = "DB_PASS=mySecret123!\nexport OPENAI_API_KEY=\"super-secret-val\"\n$env:ODOO_PASSWORD = 'admin_99'\nAPI_KEY=abc987654 cargo test";
    let out = redact_text(input);
    assert!(out.was_redacted());
    assert_eq!(
        out.text,
        "DB_PASS=[REDACTED:env_secret]\nexport OPENAI_API_KEY=\"[REDACTED:env_secret]\"\n$env:ODOO_PASSWORD = '[REDACTED:env_secret]'\nAPI_KEY=[REDACTED:env_secret] cargo test"
    );
    assert_eq!(out.total_replacements, 4);
}

#[test]
fn redacts_connection_string_passwords_preserving_host() {
    let input = "DATABASE_URL=postgres://admin:S3cr3tPass@db.internal:5432/prod and redis://:r3disPass@cache:6379/0";
    let out = redact_text(input);
    assert_eq!(
        out.text,
        "DATABASE_URL=postgres://admin:[REDACTED:connection_string]@db.internal:5432/prod and redis://:[REDACTED:connection_string]@cache:6379/0"
    );
    assert_eq!(out.counts_by_kind.get("connection_string"), Some(&2));
}

#[test]
fn keeps_credential_free_urls_intact() {
    let input =
        "DATABASE_URL=postgres://localhost:5432/eling_dev https://github.com/withabdul/eling";
    let out = redact_text(input);
    assert!(!out.was_redacted());
    assert_eq!(out.text, input);
}

#[test]
fn redacts_auth_headers_and_jwts() {
    let jwt = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c";
    let input = format!(
        "curl -H 'Authorization: Bearer tok_live_1234567890ab' -H 'Authorization: Basic dXNlcjpwYXNzMTIzNDU=' -H 'X-API-Key: k9_secret_abcdef12' raw={jwt}"
    );
    let out = redact_text(&input);
    assert_eq!(
        out.text,
        "curl -H 'Authorization: Bearer [REDACTED:auth_header]' -H 'Authorization: Basic [REDACTED:auth_header]' -H 'X-API-Key: [REDACTED:auth_header]' raw=[REDACTED:jwt]"
    );
}

#[test]
fn redacts_provider_tokens_and_pem_private_keys() {
    let openai = format!("sk-proj-{}", "aB3dE6gH9jK2mN5pQ8rS1t");
    let github = format!("ghp_{}", "1234567890abcdef1234567890abcdef1234");
    let aws = "AKIAIOSFODNN7EXAMPLE";
    let pem = "-----BEGIN RSA PRIVATE KEY-----\nMIIEpAIBAAKCAQEA1234567890\n-----END RSA PRIVATE KEY-----";
    let input = format!("keys: {openai} {github} {aws}\n{pem}");
    let out = redact_text(&input);
    assert_eq!(
        out.text,
        "keys: [REDACTED:api_key] [REDACTED:api_key] [REDACTED:api_key]\n[REDACTED:private_key]"
    );
}

#[test]
fn preserves_normal_code_symbols_and_placeholders() {
    let input = "\
let password = self.get_password();\n\
if token == \"expected_val\" { return true; }\n\
struct Cfg { api_key: Option<String>, max_tokens: usize }\n\
NODE_ENV=production PORT=8080 RUST_LOG=debug MAX_TOKENS=4096\n\
API_KEY=$OPENAI_API_KEY DB_PASS=<your-password> SECRET=changeme\n\
Cross-project sentinel token: E_ALPHA_BETA_42 and env secret: STRIPE_SECRET_KEY\n\
The basic architecture uses bearer authentication for endpoints.";
    let out = redact_text(input);
    assert!(!out.was_redacted(), "unexpected redaction: {}", out.text);
}

#[test]
fn respects_allowlist_disabled_kinds_and_idempotency() {
    let mut cfg = RedactionConfig::default();
    cfg.apply_file_config(&RedactionFileConfig {
        enabled: Some(true),
        allow_values: vec!["local-dev-pass-99".to_string()],
        allow_keys: vec!["ODOO_PASS".to_string()],
        disabled_kinds: vec!["jwt".to_string()],
    });
    let jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3OCJ9.SflKxwRJSMeKKF2QT4fwpMeJf36POk6y";
    let input = format!("DB_PASS=local-dev-pass-99 ODOO_PASS=admin123 API_KEY=realSecret999 {jwt}");
    let once = redact_text_with_config(&input, &cfg);
    assert_eq!(
        once.text,
        format!("DB_PASS=local-dev-pass-99 ODOO_PASS=admin123 API_KEY=[REDACTED:env_secret] {jwt}")
    );
    let twice = redact_text_with_config(&once.text, &cfg);
    assert!(!twice.was_redacted());
    assert_eq!(twice.text, once.text);
    assert!(cfg.disabled_kinds.contains(&RedactionKind::Jwt));
}
