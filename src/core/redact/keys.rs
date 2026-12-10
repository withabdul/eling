const EXCLUDED_EXACT_KEYS: &[&str] = &[
    "max_tokens",
    "min_tokens",
    "prompt_tokens",
    "completion_tokens",
    "total_tokens",
    "token_estimate",
    "token_budget",
    "token_count",
    "context_tokens",
    "public_key",
    "pub_key",
    "ssh_public_key",
    "author_id",
    "session_id",
    "client_id",
    "key_id",
    "token_id",
];

const NON_SECRET_SUFFIXES: &[&str] = &[
    "file",
    "path",
    "dir",
    "directory",
    "env",
    "name",
    "header",
    "prefix",
    "suffix",
    "type",
    "kind",
    "mode",
    "enabled",
    "disabled",
    "flag",
    "timeout",
    "ttl",
    "expiry",
    "expires",
    "duration",
    "length",
    "len",
    "count",
    "limit",
    "max",
    "min",
    "host",
    "hostname",
    "port",
    "user",
    "username",
    "email",
    "mail",
    "alg",
    "algorithm",
    "issuer",
    "audience",
    "scope",
    "scopes",
    "version",
    "format",
    "encoding",
    "label",
    "hint",
    "placeholder",
    "example",
    "schema",
    "table",
    "column",
    "field",
    "index",
    "status",
    "state",
    "error",
    "msg",
    "message",
    "id",
    "ids",
    "policy",
    "strategy",
    "provider",
    "source",
    "target",
];

const DIRECT_SECRET_SEGMENTS: &[&str] = &[
    "password",
    "passwd",
    "pwd",
    "secret",
    "apikey",
    "token",
    "passphrase",
    "credential",
    "credentials",
    "dsn",
    "pgpassword",
];

const KEY_QUALIFIERS: &[&str] = &[
    "api",
    "private",
    "access",
    "auth",
    "signing",
    "encryption",
    "master",
    "client",
    "webhook",
    "session",
    "cookie",
    "jwt",
    "bearer",
    "app",
];

const PASS_QUALIFIERS: &[&str] = &[
    "db", "database", "odoo", "smtp", "redis", "pg", "postgres", "mysql", "mongo", "admin", "root",
    "user", "app", "ftp", "ssh", "proxy", "basic", "auth", "mail",
];

pub(super) fn is_sensitive_key(key: &str) -> bool {
    if key.is_empty() || EXCLUDED_EXACT_KEYS.contains(&key) {
        return false;
    }
    let segments: Vec<&str> = key.split(['_', '-']).filter(|s| !s.is_empty()).collect();
    let Some(&last) = segments.last() else {
        return false;
    };
    if NON_SECRET_SUFFIXES.contains(&last) {
        return false;
    }
    if segments.iter().any(|s| DIRECT_SECRET_SEGMENTS.contains(s)) {
        return true;
    }
    if segments.contains(&"key") && segments.iter().any(|s| KEY_QUALIFIERS.contains(s)) {
        return true;
    }
    if segments.contains(&"pass")
        && (segments.len() == 1 || segments.iter().any(|s| PASS_QUALIFIERS.contains(s)))
    {
        return true;
    }
    matches!(
        key,
        "database_url" | "db_url" | "connection_string" | "conn_str" | "pat" | "bearer"
    )
}
