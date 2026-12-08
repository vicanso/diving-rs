//! Path-based sensitive-file and bloat heuristics used during analysis.
//!
//! These never open file contents — only path / name patterns. Content-level
//! secret scanning is intentionally out of scope.

use crate::error::{Error, Result};
use diving_model::heuristics::has_path_frag;
use glob::{MatchOptions, Pattern};
use memchr::memchr;
use memchr::memmem::Finder;
use std::borrow::Cow;
use std::str::from_utf8;
use std::sync::OnceLock;

const GLOB_OPTS: MatchOptions = MatchOptions {
    case_sensitive: false,
    require_literal_separator: false,
    require_literal_leading_dot: false,
};

fn glob_matches(pattern: &Pattern, path: &str) -> bool {
    if pattern.matches_with(path, GLOB_OPTS) {
        return true;
    }
    // Also match against the filename alone so `*.pem` hits `a/b/c.pem`.
    let filename = path.rsplit('/').next().unwrap_or(path);
    pattern.matches_with(filename, GLOB_OPTS)
}

/// A custom sensitive-file glob pattern and the risk label reported on match.
#[derive(Debug, Clone)]
pub struct SensitiveRule {
    pub pattern: Pattern,
    pub reason: String,
}

/// Custom sensitive-file additions and suppressions applied on top of the
/// built-in path rules.
#[derive(Debug, Clone, Default)]
pub struct SensitivePatterns {
    patterns: Vec<SensitiveRule>,
    ignores: Vec<Pattern>,
}

impl SensitivePatterns {
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a glob pattern flagging matching paths as sensitive.
    pub fn add_pattern(&mut self, pattern: &str, reason: impl Into<String>) -> Result<&mut Self> {
        let compiled = Pattern::new(pattern.trim()).map_err(|e| Error::InvalidConfig {
            message: format!("invalid sensitive pattern `{pattern}`: {e}"),
        })?;
        self.patterns.push(SensitiveRule {
            pattern: compiled,
            reason: reason.into(),
        });
        Ok(self)
    }

    /// Add a glob pattern suppressing built-in or custom sensitive-file matches.
    pub fn add_ignore(&mut self, pattern: &str) -> Result<&mut Self> {
        let compiled = Pattern::new(pattern.trim()).map_err(|e| Error::InvalidConfig {
            message: format!("invalid sensitive ignore pattern `{pattern}`: {e}"),
        })?;
        self.ignores.push(compiled);
        Ok(self)
    }

    /// Parse rules from text using the `~/.diving/sensitive-files` line format:
    /// - `<glob-pattern>` — flag with reason `"Custom sensitive file"`
    /// - `<glob-pattern> | <reason>` — flag with a custom reason
    /// - `!<glob-pattern>` — suppress built-in or custom matches
    ///
    /// Blank lines, `#` comments, and malformed patterns are skipped.
    pub fn parse_rules(content: &str) -> Self {
        let mut patterns = vec![];
        let mut ignores = vec![];
        for line in content.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(rest) = line.strip_prefix('!') {
                if let Ok(pat) = Pattern::new(rest.trim()) {
                    ignores.push(pat);
                }
            } else {
                let (pat_str, reason) = if let Some(pos) = line.find('|') {
                    (line[..pos].trim_end(), line[pos + 1..].trim().to_string())
                } else {
                    (line, "Custom sensitive file".to_string())
                };
                if let Ok(pat) = Pattern::new(pat_str) {
                    patterns.push(SensitiveRule {
                        pattern: pat,
                        reason,
                    });
                }
            }
        }
        Self { patterns, ignores }
    }

    /// Return the reason string if `path` matches a custom pattern and is not
    /// suppressed by an ignore rule.
    pub fn check(&self, path: &str) -> Option<&str> {
        for p in &self.patterns {
            if glob_matches(&p.pattern, path) {
                if self.is_ignored(path) {
                    return None;
                }
                return Some(&p.reason);
            }
        }
        None
    }

    /// Return true if `path` is suppressed by an ignore rule.
    pub fn is_ignored(&self, path: &str) -> bool {
        self.ignores.iter().any(|ig| glob_matches(ig, path))
    }

    /// Evaluate both built-in rules and custom additions/suppressions for `path`.
    pub(crate) fn evaluate_path(&self, path: &str) -> Option<String> {
        if let Some(reason) = is_sensitive_file(path) {
            if self.is_ignored(path) {
                None
            } else {
                Some(reason.to_string())
            }
        } else {
            self.check(path).map(str::to_string)
        }
    }
}

fn to_ascii_lower_cow(s: &str) -> Cow<'_, str> {
    if s.bytes().any(|b| b.is_ascii_uppercase()) {
        Cow::Owned(s.to_ascii_lowercase())
    } else {
        Cow::Borrowed(s)
    }
}

fn is_public_ca_store(pl: &str, fl: &str) -> bool {
    const CA_DIRS: &[&str] = &[
        "etc/ssl/certs/",
        "etc/ssl1.1/certs/",
        "etc/pki/tls/certs/",
        "etc/pki/ca-trust/",
        "etc/ca-certificates/",
        "usr/share/ca-certificates/",
        "usr/local/share/ca-certificates/",
        "usr/lib/ssl/certs/",
    ];
    if CA_DIRS.iter().any(|d| has_path_frag(pl, d)) {
        return true;
    }
    const CA_BUNDLES: &[&str] = &[
        "ca-certificates.crt",
        "ca-bundle.crt",
        "ca-bundle.pem",
        "tls-ca-bundle.pem",
        "cacert.pem",
    ];
    if CA_BUNDLES.contains(&fl) {
        return true;
    }
    if fl == "cert.pem"
        && (pl.starts_with("etc/ssl")
            || pl.starts_with("etc/pki/tls")
            || pl.contains("/ssl/")
            || pl.contains("/ssl1.1/")
            || pl.contains("/tls/"))
    {
        return true;
    }
    false
}

/// Check whether a file path looks like a sensitive/secret file.
/// Returns a short description of the risk, or None if not sensitive.
pub(crate) fn is_sensitive_file(path: &str) -> Option<&'static str> {
    if path.is_empty() {
        return None;
    }
    let filename = path.rsplit('/').next().unwrap_or(path);
    let fl_cow = to_ascii_lower_cow(filename);
    let fl = fl_cow.as_ref();

    if fl == ".env" || fl.starts_with(".env.") || fl.ends_with(".env") {
        return Some(".env file");
    }
    if matches!(
        fl,
        "id_rsa" | "id_dsa" | "id_ecdsa" | "id_ed25519" | "id_ecdsa_sk" | "id_ed25519_sk"
    ) {
        return Some("SSH private key");
    }
    if fl == "credentials" && contains_ignore_ascii_case(path, "/.aws/credentials") {
        return Some("AWS credentials");
    }
    let maybe_key_or_cert = fl.ends_with(".pem")
        || fl.ends_with(".p12")
        || fl.ends_with(".pfx")
        || fl.ends_with(".jks")
        || fl.ends_with(".keystore")
        || fl.ends_with(".key");
    if maybe_key_or_cert {
        let pl_cow = to_ascii_lower_cow(path);
        let pl = pl_cow.as_ref();
        if is_public_ca_store(pl, fl) {
            return None;
        }
        if fl.ends_with(".key") && pl.contains("/node_modules/") {
            // Public/test keys inside node_modules are ignored; fall through to remaining checks.
        } else {
            return Some("Private key / certificate");
        }
    }
    if fl == "config.json" && ends_with_ignore_ascii_case(path, ".docker/config.json") {
        return Some("Docker registry credentials");
    }
    if fl == ".netrc" || fl == ".git-credentials" {
        return Some("Git / network credentials");
    }
    if fl == "kubeconfig" || fl.ends_with(".kubeconfig") {
        return Some("Kubernetes config");
    }
    if fl.ends_with(".tfvars") || fl == "terraform.tfstate" {
        return Some("Terraform secrets");
    }
    if fl.ends_with("-key.json")
        || ((fl.starts_with("service_account") || fl.starts_with("service-account"))
            && fl.ends_with(".json"))
    {
        return Some("Service account key");
    }
    if fl == ".htpasswd" {
        return Some("Password file");
    }
    if contains_git_segment_ci(path) {
        return Some(".git directory (SCM history)");
    }
    None
}

fn contains_ignore_ascii_case(haystack: &str, needle_lower: &str) -> bool {
    let hb = haystack.as_bytes();
    let nb = needle_lower.as_bytes();
    if hb.len() < nb.len() {
        return false;
    }
    hb.windows(nb.len()).any(|w| w.eq_ignore_ascii_case(nb))
}

fn contains_git_segment_ci(path: &str) -> bool {
    let bytes = path.as_bytes();
    let mut start = 0usize;
    while start + 5 <= bytes.len() {
        if bytes[start] == b'.' && bytes[start..start + 5].eq_ignore_ascii_case(b".git/") {
            return true;
        }
        let Some(slash) = memchr(b'/', &bytes[start..]) else {
            break;
        };
        start += slash + 1;
    }
    false
}

/// Maximum file size scanned for inline secrets during the single-pass tar scan (1 MiB).
pub(crate) const MAX_CONTENT_SECRET_SCAN_BYTES: u64 = 1024 * 1024;

struct SecretFinders {
    begin_priv: Finder<'static>,
    end_priv: Finder<'static>,
    akia: Finder<'static>,
    asia: Finder<'static>,
    prefixed: [(Finder<'static>, usize, &'static str); 9],
}

fn secret_finders() -> &'static SecretFinders {
    static FINDERS: OnceLock<SecretFinders> = OnceLock::new();
    FINDERS.get_or_init(|| SecretFinders {
        begin_priv: Finder::new("-----BEGIN "),
        end_priv: Finder::new(" PRIVATE KEY-----"),
        akia: Finder::new("AKIA"),
        asia: Finder::new("ASIA"),
        prefixed: [
            (
                Finder::new("ghp_"),
                30,
                "GitHub personal access token (content)",
            ),
            (Finder::new("gho_"), 30, "GitHub OAuth token (content)"),
            (
                Finder::new("ghu_"),
                30,
                "GitHub user-to-server token (content)",
            ),
            (Finder::new("ghs_"), 30, "GitHub server token (content)"),
            (
                Finder::new("github_pat_"),
                20,
                "GitHub fine-grained token (content)",
            ),
            (Finder::new("xoxb-"), 20, "Slack bot token (content)"),
            (Finder::new("xoxp-"), 20, "Slack user token (content)"),
            (
                Finder::new("sk_live_"),
                16,
                "Stripe live secret key (content)",
            ),
            (Finder::new("AIza"), 35, "Google API key (content)"),
        ],
    })
}

/// Fast pre-filter deciding whether a tar entry is worth reading for content-level
/// secret scanning (small regular text/config/script files outside system binary dirs).
pub(crate) fn should_scan_content(path: &str, size: u64) -> bool {
    if size == 0 || size > MAX_CONTENT_SECRET_SCAN_BYTES {
        return false;
    }
    let clean = path.trim_start_matches("./").trim_start_matches('/');
    let pl_cow = to_ascii_lower_cow(clean);
    let pl = pl_cow.as_ref();
    // Skip OS/runtime bulk directories where high-volume static data lives.
    for skip in [
        "usr/share/",
        "usr/include/",
        "usr/lib/",
        "usr/lib64/",
        "lib/",
        "lib64/",
        "var/lib/dpkg/",
        "var/lib/apt/",
        "var/lib/rpm/",
        "var/cache/",
        "node_modules/",
    ] {
        if pl.starts_with(skip) {
            return false;
        }
    }
    let file = pl.rsplit('/').next().unwrap_or(pl);
    if is_public_ca_store(pl, file) {
        return false;
    }
    // Skip obvious binary / media / archive extensions.
    if let Some((_, ext)) = file.rsplit_once('.') {
        if matches!(
            ext,
            "so" | "a"
                | "o"
                | "pyc"
                | "pyo"
                | "whl"
                | "jar"
                | "class"
                | "wasm"
                | "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "webp"
                | "ico"
                | "svg"
                | "woff"
                | "woff2"
                | "ttf"
                | "otf"
                | "eot"
                | "mp3"
                | "mp4"
                | "pdf"
                | "zip"
                | "gz"
                | "bz2"
                | "xz"
                | "zst"
                | "tar"
                | "db"
                | "sqlite"
                | "bin"
                | "exe"
                | "dll"
                | "dylib"
        ) {
            return false;
        }
    }
    true
}

/// Zero-regex content-level secret detector for small text files (<= 1 MiB).
pub(crate) fn scan_content_secrets(path: &str, bytes: &[u8]) -> Option<&'static str> {
    if bytes.is_empty() || bytes.len() > MAX_CONTENT_SECRET_SCAN_BYTES as usize {
        return None;
    }
    // Reject binary files (NUL byte in prefix).
    let sniff = &bytes[..bytes.len().min(4096)];
    if memchr(0, sniff).is_some() {
        return None;
    }
    let text = from_utf8(bytes).ok()?;
    let finders = secret_finders();

    // 1. PEM private key headers
    if finders.begin_priv.find(bytes).is_some() && finders.end_priv.find(bytes).is_some() {
        return Some("Embedded private key (content)");
    }

    // 2. High-confidence provider token prefixes
    if contains_aws_access_key(bytes, &finders.akia)
        || contains_aws_access_key(bytes, &finders.asia)
    {
        return Some("AWS Access Key ID (content)");
    }
    for (finder, min_tail, reason) in &finders.prefixed {
        if contains_prefixed_token(bytes, finder, *min_tail) {
            return Some(reason);
        }
    }

    // 3. Hardcoded secret assignments in .env / config files
    let file = path
        .trim_start_matches("./")
        .rsplit('/')
        .next()
        .unwrap_or(path);
    let fl_cow = to_ascii_lower_cow(file);
    let fl = fl_cow.as_ref();
    let is_config_file = fl.starts_with(".env")
        || fl.ends_with(".env")
        || fl.ends_with(".yml")
        || fl.ends_with(".yaml")
        || fl.ends_with(".toml")
        || fl.ends_with(".ini")
        || fl.ends_with(".properties")
        || fl.ends_with(".conf");
    if is_config_file && has_hardcoded_secret_assignment(text) {
        return Some("Hardcoded secret assignment (content)");
    }

    None
}

fn contains_aws_access_key(bytes: &[u8], finder: &Finder<'static>) -> bool {
    let prefix_len = finder.needle().len();
    let mut offset = 0usize;
    while let Some(rel) = finder.find(&bytes[offset..]) {
        let idx = offset + rel;
        let tail_start = idx + prefix_len;
        let candidate = &bytes[tail_start..];
        if candidate.len() >= 16
            && candidate[..16]
                .iter()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            let next_ok = candidate.get(16).is_none_or(|b| !b.is_ascii_alphanumeric());
            let prev_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
            if prev_ok && next_ok {
                return true;
            }
        }
        offset = tail_start;
    }
    false
}

fn contains_prefixed_token(bytes: &[u8], finder: &Finder<'static>, min_tail: usize) -> bool {
    let prefix_len = finder.needle().len();
    let mut offset = 0usize;
    while let Some(rel) = finder.find(&bytes[offset..]) {
        let idx = offset + rel;
        let prev_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let after = &bytes[idx + prefix_len..];
        let tail_len = after
            .iter()
            .take_while(|b| b.is_ascii_alphanumeric() || **b == b'_' || **b == b'-')
            .count();
        if prev_ok && tail_len >= min_tail {
            return true;
        }
        offset = idx + prefix_len;
    }
    false
}

fn ends_with_ignore_ascii_case(haystack: &str, suffix: &str) -> bool {
    haystack.len() >= suffix.len()
        && haystack[haystack.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
}

fn is_sensitive_assignment_key(key: &str) -> bool {
    ends_with_ignore_ascii_case(key, "_SECRET")
        || ends_with_ignore_ascii_case(key, "_PASSWORD")
        || ends_with_ignore_ascii_case(key, "_API_KEY")
        || ends_with_ignore_ascii_case(key, "_TOKEN")
        || key.eq_ignore_ascii_case("DATABASE_URL")
        || key.eq_ignore_ascii_case("AWS_SECRET_ACCESS_KEY")
}

fn has_hardcoded_secret_assignment(text: &str) -> bool {
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with("//") {
            continue;
        }
        let Some((raw_key, raw_val)) = trimmed.split_once('=').or_else(|| trimmed.split_once(':'))
        else {
            continue;
        };
        let key = raw_key
            .trim()
            .trim_start_matches("export ")
            .trim_matches(['"', '\'']);
        if !is_sensitive_assignment_key(key) {
            continue;
        }
        let val = raw_val
            .split('#')
            .next()
            .unwrap_or(raw_val)
            .trim()
            .trim_matches(['"', '\'', ',']);
        if val.len() < 12 {
            continue;
        }
        if val.starts_with('$') || val.starts_with("{{") || val.starts_with('<') {
            continue;
        }
        let val_lower = to_ascii_lower_cow(val);
        let is_placeholder = val_lower.contains("changeme")
            || val_lower.contains("example")
            || val_lower.contains("placeholder")
            || val_lower.contains("your_")
            || val_lower.contains("xxx");
        if !is_placeholder {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ca_bundles_are_not_flagged_as_secrets() {
        assert_eq!(is_sensitive_file("etc/ssl/cert.pem"), None);
        assert_eq!(is_sensitive_file("etc/ssl1.1/cert.pem"), None);
        assert_eq!(is_sensitive_file("etc/ssl/certs/ca-certificates.crt"), None);
        assert_eq!(is_sensitive_file("etc/pki/tls/certs/ca-bundle.crt"), None);
        assert_eq!(
            is_sensitive_file("usr/share/ca-certificates/mozilla/GlobalSign.crt"),
            None
        );
    }

    #[test]
    fn real_private_keys_still_flagged() {
        assert!(is_sensitive_file("etc/ssl/private/server.key").is_some());
        assert!(is_sensitive_file("app/config/id_rsa").is_some());
        assert!(is_sensitive_file("home/user/secret.pem").is_some());
        assert!(is_sensitive_file("opt/app/keystore.jks").is_some());
    }

    #[test]
    fn custom_sensitive_patterns_support_additions_and_ignores() {
        let rules = SensitivePatterns::parse_rules(
            "# comment\n\n**/*.vault-token | Vault token\n!**/.env.example\n!**/certs/app.pem\n",
        );
        assert_eq!(
            rules.evaluate_path("app/prod.vault-token").as_deref(),
            Some("Vault token")
        );
        assert_eq!(rules.evaluate_path("app/.env.example"), None);
        assert_eq!(rules.evaluate_path("app/certs/app.pem"), None);
        assert_eq!(
            rules.evaluate_path("app/secret.pem").as_deref(),
            Some("Private key / certificate")
        );
    }

    #[test]
    fn content_secret_scanner_detects_keys_and_ignores_placeholders() {
        assert!(scan_content_secrets(
            "app/config.txt",
            b"-----BEGIN RSA PRIVATE KEY-----\nMIIE...\n-----END RSA PRIVATE KEY-----"
        )
        .is_some());
        assert!(scan_content_secrets("app/app.py", b"AWS_ID = \"AKIAIOSFODNN7EXAMPLE\"").is_some());
        assert!(
            scan_content_secrets("app/.env", b"API_SECRET=super_secret_prod_value_998877")
                .is_some()
        );
        assert_eq!(
            scan_content_secrets("app/.env", b"API_SECRET=${MY_SECRET_FROM_VAULT}"),
            None
        );
        assert_eq!(
            scan_content_secrets("app/.env", b"API_SECRET=your_example_placeholder"),
            None
        );
        assert_eq!(
            scan_content_secrets("app/bin", b"\x7fELF\0\0AKIAIOSFODNN7EXAMPLE"),
            None
        );
    }
}
