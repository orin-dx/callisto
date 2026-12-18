use std::time::Duration;

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum RegistryError {
    #[error("Rate limited. Retry after {0:?}")]
    RateLimited(Duration),
    #[error("Authentication failed: {0}")]
    AuthFailed(String),
    #[error("Other registry error: {0}")]
    Other(String),
}

/// What a publish client's output means when it did not fail.
///
/// `cargo publish`, `npm publish` and `twine upload` report "this version is already on the index" as their own
/// outcome, so the publish itself says whether the version was newly uploaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PublishOutcome {
    /// The package/version was newly uploaded to the registry by this call.
    Published,
    /// The package/version was already present on the registry; this call
    /// took no publishing action.
    AlreadyPublished,
}

/// Redacts every occurrence of any non-empty string in `secrets` from
/// `text`, replacing each with `[REDACTED]`, then strips any URL userinfo
/// component (`scheme://user:pass@host` -> `scheme://host`) regardless of
/// whether it matched a known secret.
///
/// Callers use this on raw subprocess stderr before it's embedded in a
/// [`RegistryError`] and, downstream, a JSON report or CI log — registry
/// CLIs (`cargo publish`, `npm publish`, `twine upload`) can echo a
/// credential verbatim in their own error diagnostics on auth failure.
///
/// Pure and injectable (`secrets` rather than reading the environment
/// directly) so it stays deterministic and test-friendly; see
/// [`known_credential_env_values`] for the real caller-side source of
/// `secrets`.
pub fn redact_known_secrets(text: &str, secrets: &[String]) -> String {
    let mut redacted = text.to_string();
    // Longest first, so a secret that contains another is replaced whole instead of left part visible.
    let mut longest_first: Vec<&String> = secrets.iter().filter(|secret| !secret.is_empty()).collect();
    longest_first.sort_by_key(|secret| std::cmp::Reverse(secret.len()));
    for secret in longest_first {
        redacted = redacted.replace(secret.as_str(), "[REDACTED]");
    }
    redact_url_userinfo(&redact_token_shapes(&redacted))
}

/// Token prefixes, the shortest run after each that counts as a token, so ordinary words are left alone.
const TOKEN_PREFIXES: &[(&str, usize)] = &[
    ("npm_", 20),
    ("ghp_", 20),
    ("gho_", 20),
    ("ghu_", 20),
    ("ghs_", 20),
    ("ghr_", 20),
    ("github_pat_", 20),
    ("pypi-", 20),
];

fn is_token_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '-')
}

/// Masks credentials that a registry tool echoes although none of them is in a known environment variable: tokens
/// with a well-known prefix, `Bearer` values and the value of an `.npmrc` `_authToken`, `_auth` or `_password` line.
fn redact_token_shapes(text: &str) -> String {
    let mut redacted = text.to_string();
    for (prefix, min_len) in TOKEN_PREFIXES {
        redacted = mask_after(
            &redacted,
            prefix,
            true,
            |value| value.chars().take_while(|c| is_token_char(*c)).count(),
            *min_len,
        );
    }
    redacted = mask_bearer(&redacted);
    for key in ["_authToken=", "_auth=", "_password="] {
        redacted = mask_after(
            &redacted,
            key,
            false,
            |value| {
                value
                    .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
                    .unwrap_or(value.len())
            },
            1,
        );
    }
    redacted
}

/// Replaces `prefix` plus the value that follows with `[REDACTED]` (a `key=` keeps the key). `value_len` measures the
/// value, in bytes of its leading run, and a value shorter than `min_len` characters is not a credential. A `prefix`
/// glued to a preceding word is not a token start when `word_boundary` is set, and `${NAME}` placeholders are kept.
fn mask_after(
    text: &str,
    prefix: &str,
    word_boundary: bool,
    value_len: impl Fn(&str) -> usize,
    min_len: usize,
) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(position) = rest.find(prefix) {
        let (before, from_prefix) = rest.split_at(position);
        let after_prefix = &from_prefix[prefix.len()..];
        let boundary_ok = !word_boundary || before.chars().next_back().is_none_or(|c| !is_token_char(c));
        let measured = value_len(after_prefix);
        let value = &after_prefix[..measured];
        let long_enough = value.chars().count() >= min_len && !value.starts_with("${");
        result.push_str(before);
        if boundary_ok && long_enough {
            if word_boundary {
                result.push_str("[REDACTED]");
            } else {
                result.push_str(prefix);
                result.push_str("[REDACTED]");
            }
            rest = &after_prefix[measured..];
        } else {
            result.push_str(prefix);
            rest = after_prefix;
        }
    }
    result.push_str(rest);
    result
}

/// Masks the credential after `Bearer ` (any case) when it is long enough to be one, so prose such as
/// `Bearer authentication failed` is kept.
fn mask_bearer(text: &str) -> String {
    let lower = text.to_ascii_lowercase();
    let mut result = String::with_capacity(text.len());
    let mut cursor = 0;
    while let Some(found) = lower[cursor..].find("bearer ") {
        let start = cursor + found;
        let value_start = start + "bearer ".len();
        let value_len = text[value_start..]
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
            .unwrap_or(text.len() - value_start);
        result.push_str(&text[cursor..value_start]);
        if value_len >= 16 {
            result.push_str("[REDACTED]");
            cursor = value_start + value_len;
        } else {
            cursor = value_start;
        }
    }
    result.push_str(&text[cursor..]);
    result
}

/// Filters an env-var snapshot down to registry-credential values this
/// codebase's publish flow reads: the names in [`SECRET_CREDENTIAL_ENV`], plus any
/// `CARGO_REGISTRIES_<NAME>_TOKEN` (operator-configured, unbounded name,
/// so matched by pattern). `GITHUB_TOKEN`/`GH_TOKEN` cover GitHub Actions'
/// ambient credential -- `redact_url_userinfo` already catches its most
/// realistic leak shape (an authenticated remote URL) independently, but
/// matching the env var names directly is cheap insurance against other
/// leak shapes.
///
/// Takes the snapshot as a parameter (callers pass `std::env::vars()`)
/// rather than reading the environment directly -- deterministic, no
/// process-env mutation in tests.
pub fn known_credential_env_values(vars: impl Iterator<Item = (String, String)>) -> Vec<String> {
    vars.filter(|(key, value)| {
        !value.is_empty()
            && (SECRET_CREDENTIAL_ENV.contains(&key.as_str())
                || (key.starts_with("CARGO_REGISTRIES_") && key.ends_with("_TOKEN"))
                || (value.len() >= MIN_SECRET_VALUE_LEN && SECRET_NAME_SUFFIXES.iter().any(|s| key.ends_with(s))))
    })
    .map(|(_, value)| value)
    .collect()
}

/// Any variable named like a secret has its value redacted too, unless the value is so short that masking it would
/// mangle ordinary text.
const SECRET_NAME_SUFFIXES: &[&str] = &["_TOKEN", "_SECRET", "_PASSWORD"];
const MIN_SECRET_VALUE_LEN: usize = 8;

/// The environment variables whose values are secrets. A username and the paths of generated config files
/// (`TWINE_USERNAME`, `NPM_CONFIG_USERCONFIG`, `CALLISTO_PUBLISH_NPM_CONFIG`) are credentials to keep out of
/// unrelated children but are not secret values, so they are not listed.
pub const SECRET_CREDENTIAL_ENV: &[&str] = &[
    "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
    "NPM_TOKEN",
    "NPM_CONFIG_TOKEN",
    "NODE_AUTH_TOKEN",
    "PYPI_TOKEN",
    "TWINE_PASSWORD",
    "CARGO_REGISTRY_TOKEN",
    "GITHUB_TOKEN",
    "GH_TOKEN",
];

/// The one definition of "how this workspace redacts a subprocess's stderr":
/// [`redact_known_secrets`] over [`known_credential_env_values`] of the live
/// environment. Every path that puts child stderr in front of a human -- the
/// live echo, [`crate::CommandOutput::redacted_stderr`], and the
/// `CommandFailure::NonZeroExit` diagnostic -- composes it here rather than
/// repeating the composition, so none of them can drift out of step.
///
/// Reads the environment, so it is deliberately not the pure primitive;
/// unit tests target [`redact_known_secrets`] with an explicit secret list.
pub fn redact_command_stderr(stderr: &str) -> String {
    redact_known_secrets(stderr, &known_credential_env_values(std::env::vars()))
}

/// Strips a URL's userinfo (`user:pass@` between `scheme://` and the
/// host) from every `scheme://...` occurrence in `text`, replacing it
/// with `[REDACTED]@`. Token-by-token: within the span from `scheme://`
/// to the next whitespace/quote/`<`/`>`, everything up to the *last* `@`
/// is treated as userinfo.
///
/// Deliberately conservative, not strictly RFC 3986-aware: userinfo with
/// a raw `/` or a second `@` (an unescaped base64-ish token) is realistic
/// in free-form CLI stderr, and using the *first* `@` would under-redact
/// exactly that case. Cost: a rare false positive (an `@` that's really
/// part of a path, e.g. an npm scoped package in
/// `registry.npmjs.org/@myorg/pkg`, gets redacted too) -- acceptable,
/// since over-redaction only costs log noise while under-redaction leaks
/// a credential.
fn redact_url_userinfo(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(scheme_pos) = rest.find("://") {
        let split_at = scheme_pos + 3;
        result.push_str(&rest[..split_at]);
        let after = &rest[split_at..];
        let stop = after
            .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
            .unwrap_or(after.len());
        let candidate = &after[..stop];
        if let Some(at_pos) = candidate.rfind('@') {
            result.push_str("[REDACTED]@");
            rest = &after[at_pos + 1..];
            continue;
        }
        rest = after;
    }
    result.push_str(rest);
    result
}

#[cfg(test)]
mod tests;
