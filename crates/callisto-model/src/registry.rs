use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use crate::RegistryKey;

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
/// `cargo publish` and `npm publish` report "this version is already on the index" as their own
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
/// CLIs (`cargo publish`, `npm publish`, `uv publish`) can echo a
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
    ("cio", 28),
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
        let (quote, unquoted) = if !word_boundary {
            match after_prefix.as_bytes().first() {
                Some(&b'"') => ("\"", &after_prefix[1..]),
                Some(&b'\'') => ("'", &after_prefix[1..]),
                _ => ("", after_prefix),
            }
        } else {
            ("", after_prefix)
        };
        let measured = value_len(unquoted);
        let value = &unquoted[..measured];
        let long_enough = value.chars().count() >= min_len && !value.starts_with("${");
        result.push_str(before);
        if boundary_ok && long_enough {
            if word_boundary {
                result.push_str("[REDACTED]");
            } else {
                result.push_str(prefix);
                result.push_str(quote);
                result.push_str("[REDACTED]");
            }
            rest = &unquoted[measured..];
        } else {
            result.push_str(prefix);
            rest = after_prefix;
        }
    }
    result.push_str(rest);
    result
}

/// Whether `value` after `Basic ` looks like a base64 credential rather than prose.
fn looks_like_basic_credential(value: &str) -> bool {
    if value.len() >= 16 {
        return true;
    }
    value.len() >= 8
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        && value[1..]
            .bytes()
            .any(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || matches!(b, b'+' | b'/' | b'='))
}

/// Masks the credential after `Bearer ` or `Basic ` (any ASCII case), skipping an optional opening quote, when the
/// value looks like a credential rather than prose such as `Bearer authentication failed`.
fn mask_bearer(text: &str) -> String {
    let mut current = text.to_string();
    for (scheme, is_credential) in [
        ("bearer ", (|value: &str| value.len() >= 16) as fn(&str) -> bool),
        ("basic ", looks_like_basic_credential as fn(&str) -> bool),
    ] {
        let lower = current.to_ascii_lowercase();
        let mut result = String::with_capacity(current.len());
        let mut cursor = 0;
        while let Some(found) = lower[cursor..].find(scheme) {
            let start = cursor + found;
            let boundary_ok = current[..start].chars().next_back().is_none_or(|c| !is_token_char(c));
            let after_scheme = start + scheme.len();
            let quote_len = usize::from(matches!(current.as_bytes().get(after_scheme), Some(&b'"' | &b'\'')));
            let value_start = after_scheme + quote_len;
            let value_len = current[value_start..]
                .find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
                .unwrap_or(current.len() - value_start);
            let value = &current[value_start..value_start + value_len];
            if boundary_ok && is_credential(value) {
                result.push_str(&current[cursor..value_start]);
                result.push_str("[REDACTED]");
                cursor = value_start + value_len;
            } else {
                result.push_str(&current[cursor..after_scheme]);
                cursor = after_scheme;
            }
        }
        result.push_str(&current[cursor..]);
        current = result;
    }
    current
}

pub fn known_credential_env_values(vars: impl Iterator<Item = (String, String)>) -> Vec<String> {
    let mut secrets = Vec::new();
    for (key, value) in vars {
        if value.is_empty() {
            continue;
        }
        let is_secret = SECRET_CREDENTIAL_ENV.contains(&key.as_str())
            || CredentialPolicy::is_named_cargo_registry_token(OsStr::new(&key))
            || CredentialPolicy::is_npm_config_secret(OsStr::new(&key))
            || (value.len() >= MIN_SECRET_VALUE_LEN && SECRET_NAME_SUFFIXES.iter().any(|s| key.ends_with(s)));
        if !is_secret {
            continue;
        }
        if value.contains(['\n', '\r']) {
            for line in value.split(['\n', '\r']) {
                let trimmed = line.trim();
                let non_ws = trimmed.chars().filter(|c| !c.is_whitespace()).count();
                if non_ws >= MIN_SECRET_VALUE_LEN && trimmed != value {
                    secrets.push(trimmed.to_owned());
                }
            }
        }
        secrets.push(value);
    }
    secrets
}

/// npm `npm_config_*` environment variables carrying secret values (matched ASCII case-insensitively).
const NPM_CONFIG_SECRET_ENV: &[&str] = &[
    "npm_config_token",
    "npm_config__auth",
    "npm_config__authtoken",
    "npm_config__password",
];

/// Any variable named like a secret has its value redacted too, unless the value is so short that masking it would
/// mangle ordinary text.
const SECRET_NAME_SUFFIXES: &[&str] = &["_TOKEN", "_SECRET", "_PASSWORD"];
const MIN_SECRET_VALUE_LEN: usize = 8;

/// The environment variables whose values are secrets. A username and the paths of generated config files
/// (`UV_PUBLISH_USERNAME`, `NPM_CONFIG_USERCONFIG`, `CALLISTO_PUBLISH_NPM_CONFIG`) are credentials to keep out of
/// unrelated children but are not secret values, so they are not listed.
pub const SECRET_CREDENTIAL_ENV: &[&str] = &[
    "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
    "NPM_TOKEN",
    "NPM_CONFIG_TOKEN",
    "NODE_AUTH_TOKEN",
    "PYPI_TOKEN",
    "UV_PUBLISH_TOKEN",
    "UV_PUBLISH_PASSWORD",
    "TWINE_PASSWORD",
    "CARGO_REGISTRY_TOKEN",
    "GITHUB_TOKEN",
    "GH_TOKEN",
];

/// Single source of truth for release credentials and least-privilege child-process environments.
pub struct CredentialPolicy;

impl CredentialPolicy {
    /// Every release credential environment variable handled across build isolation, publisher runs, and child
    /// processes.
    pub const RELEASE_CREDENTIALS: &[&str] = &[
        // The job's OIDC request: no child inherits it; the npm and PyPI publishers are handed it explicitly.
        "ACTIONS_ID_TOKEN_REQUEST_TOKEN",
        "ACTIONS_ID_TOKEN_REQUEST_URL",
        "CARGO_REGISTRY_TOKEN",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "NPM_CONFIG_TOKEN",
        "NPM_CONFIG_USERCONFIG",
        "NPM_TOKEN",
        "NODE_AUTH_TOKEN",
        "PYPI_TOKEN",
        "CALLISTO_PUBLISH_NPM_CONFIG",
        "UV_PUBLISH_TOKEN",
        "UV_PUBLISH_USERNAME",
        "UV_PUBLISH_PASSWORD",
        // No tool reads these any more, but a CI still exporting them must not hand them to build backends.
        "TWINE_USERNAME",
        "TWINE_PASSWORD",
    ];

    /// Credential inputs supplied to a publisher step and scrubbed before setting the target tool's explicit variables.
    pub const ACTION_SECRET_INPUTS: &[&str] = &[
        "CARGO_REGISTRY_TOKEN",
        "GH_TOKEN",
        "GITHUB_TOKEN",
        "NPM_TOKEN",
        "PYPI_TOKEN",
        "CALLISTO_PUBLISH_NPM_CONFIG",
        "UV_PUBLISH_TOKEN",
        "UV_PUBLISH_USERNAME",
        "UV_PUBLISH_PASSWORD",
    ];

    /// Every release credential withheld from a build backend or pack step that executes project code.
    pub fn build_withheld() -> &'static [&'static str] {
        Self::RELEASE_CREDENTIALS
    }

    /// The executable basename of `program`, or `program` itself when it has no file name component.
    pub fn tool_name(program: &str) -> &str {
        Path::new(program)
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or(program)
    }

    /// The release credentials `tool` reads from its own environment. Every other release credential is removed from
    /// its child process, so a tool never sees a secret it does not use.
    pub fn credentials_needed_by(tool: &str) -> &'static [&'static str] {
        match tool {
            "npm" | "pnpm" | "yarn" | "bun" => &[
                "NPM_CONFIG_TOKEN",
                "NPM_CONFIG_USERCONFIG",
                "NPM_TOKEN",
                "NODE_AUTH_TOKEN",
            ],
            "cargo" => &["CARGO_REGISTRY_TOKEN"],
            // `gh` reads GH_TOKEN, and GITHUB_TOKEN when that is unset; it runs the attestation check and every forge
            // call, and refuses to run without a token.
            "gh" => &["GH_TOKEN", "GITHUB_TOKEN"],
            _ => &[],
        }
    }

    /// Release credentials `program` does not use and must never inherit.
    pub fn unrelated_credentials(program: &str) -> Vec<&'static str> {
        let tool = Self::tool_name(program);
        let keep = Self::credentials_needed_by(tool);
        Self::RELEASE_CREDENTIALS
            .iter()
            .copied()
            .filter(|credential| !keep.contains(credential))
            .collect()
    }

    /// Whether `name` matches Cargo's named-registry token shape (`CARGO_REGISTRIES_<NAME>_TOKEN`, ASCII
    /// case-insensitive, with a non-empty registry name).
    pub fn is_named_cargo_registry_token(name: &OsStr) -> bool {
        const PREFIX: &[u8] = b"CARGO_REGISTRIES_";
        const SUFFIX: &[u8] = b"_TOKEN";
        let bytes = name.as_encoded_bytes();
        bytes.len() > PREFIX.len() + SUFFIX.len()
            && bytes
                .get(..PREFIX.len())
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(PREFIX))
            && bytes
                .get(bytes.len() - SUFFIX.len()..)
                .is_some_and(|suffix| suffix.eq_ignore_ascii_case(SUFFIX))
    }

    /// The Cargo environment variable carrying the registry token for `registry_key` (`None` or `"crates-io"` maps to
    /// `CARGO_REGISTRY_TOKEN`; a named registry maps to `CARGO_REGISTRIES_<UPPER_UNDERSCORE>_TOKEN`).
    pub fn cargo_registry_token_env(registry_key: Option<&str>) -> String {
        match registry_key {
            None | Some(RegistryKey::CRATES_IO) => "CARGO_REGISTRY_TOKEN".to_owned(),
            Some(name) => {
                let normalized = name.to_ascii_uppercase().replace('-', "_");
                format!("CARGO_REGISTRIES_{normalized}_TOKEN")
            }
        }
    }

    /// Whether `name` is an npm `npm_config_*` secret environment variable (ASCII case-insensitive).
    pub fn is_npm_config_secret(name: &OsStr) -> bool {
        name.to_str().is_some_and(|s| {
            NPM_CONFIG_SECRET_ENV
                .iter()
                .any(|candidate| s.eq_ignore_ascii_case(candidate))
        })
    }

    /// Whether `name` is an npm `npm_config_*` auth or userconfig environment variable (ASCII case-insensitive).
    pub fn is_npm_config_credential(name: &OsStr) -> bool {
        Self::is_npm_config_secret(name)
            || name
                .to_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("npm_config_userconfig"))
    }

    /// Applies Callisto's child-process credential policy (and [`crate::vcs::GIT_ENVIRONMENT`] for `git`) to `command`.
    ///
    /// For Cargo and npm-family children, inherited dynamic or case-insensitive credentials are stripped when `remove`
    /// withholds that ecosystem's credentials *before* applying `set`, so a publisher receives only explicit overrides
    /// while a credential-free build receives none. `set` is applied as given, so a publisher such as `uv publish`
    /// gets credentials it does not own; only foreign Cargo and npm config credentials are stripped afterwards.
    pub fn apply_to_command(command: &mut Command, program: &str, remove: &[&str], set: &[(&str, &str)]) {
        let tool = Self::tool_name(program);
        if tool == "git" {
            command.envs(crate::vcs::GIT_ENVIRONMENT);
        }
        for name in Self::unrelated_credentials(program)
            .into_iter()
            .chain(remove.iter().copied())
        {
            command.env_remove(name);
        }
        let cargo_credentials_withheld = remove
            .iter()
            .any(|name| name.eq_ignore_ascii_case("CARGO_REGISTRY_TOKEN"));
        let is_npm_tool = matches!(tool, "npm" | "pnpm" | "yarn" | "bun");
        let npm_credentials_withheld = remove
            .iter()
            .any(|name| name.eq_ignore_ascii_case("NPM_TOKEN") || Self::is_npm_config_credential(OsStr::new(name)));

        if (tool == "cargo" && cargo_credentials_withheld) || (is_npm_tool && npm_credentials_withheld) {
            for (name, _) in std::env::vars_os() {
                if (tool == "cargo" && cargo_credentials_withheld && Self::is_named_cargo_registry_token(&name))
                    || (is_npm_tool && npm_credentials_withheld && Self::is_npm_config_credential(&name))
                {
                    command.env_remove(name);
                }
            }
        }

        command.envs(set.iter().copied());

        let strip_after: Vec<OsString> = std::env::vars_os()
            .map(|(name, _)| name)
            .chain(command.get_envs().map(|(name, _)| name.to_owned()))
            .filter(|name| {
                (tool != "cargo" && Self::is_named_cargo_registry_token(name))
                    || (!is_npm_tool && Self::is_npm_config_credential(name))
            })
            .collect();
        for name in strip_after {
            command.env_remove(name);
        }
        if tool == "cargo" {
            Self::pin_cargo_credential_providers(command);
        }
    }

    /// For each registry token the child holds, names Cargo's own provider, so the checkout's `.cargo/config.toml`
    /// cannot run a program that reads it. A provider set in the environment is the caller's choice and is kept.
    fn pin_cargo_credential_providers(command: &mut Command) {
        let mut child: BTreeMap<OsString, OsString> = std::env::vars_os().collect();
        for (name, value) in command.get_envs() {
            match value {
                Some(value) => child.insert(name.to_owned(), value.to_owned()),
                None => child.remove(name),
            };
        }
        for (name, value) in &child {
            if value.is_empty() || !(name == "CARGO_REGISTRY_TOKEN" || Self::is_named_cargo_registry_token(name)) {
                continue;
            }
            let Some(registry) = name.to_str().and_then(|name| name.get(..name.len() - "_TOKEN".len())) else {
                continue;
            };
            // Cargo ignores a provider variable that is not uppercase.
            let provider = OsString::from(format!("{}_CREDENTIAL_PROVIDER", registry.to_ascii_uppercase()));
            if !child.contains_key(&provider) {
                command.env(provider, "cargo:token");
            }
        }
    }

    /// Builds a [`Command`] for `program` with [`Self::apply_to_command`] applied.
    pub fn child_command(program: &str, remove: &[&str], set: &[(&str, &str)]) -> Command {
        let mut command = Command::new(program);
        Self::apply_to_command(&mut command, program, remove, set);
        command
    }
}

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
    crate::terminal::terminal_safe(&redact_known_secrets(
        stderr,
        &known_credential_env_values(std::env::vars()),
    ))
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
