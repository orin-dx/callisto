use super::*;

#[test]
fn redacts_a_known_secret_value_from_text() {
    let text = "npm ERR! 403 Forbidden - PUT https://registry.npmjs.org/pkg - token abc123secret was rejected";
    let redacted = redact_known_secrets(text, &["abc123secret".to_string()]);
    assert!(!redacted.contains("abc123secret"));
    assert!(redacted.contains("[REDACTED]"));
}

#[test]
fn a_secret_that_contains_another_is_redacted_whole_in_either_order() {
    let text = "token=abcdefgh was rejected";
    for secrets in [["abcd", "abcdefgh"], ["abcdefgh", "abcd"]] {
        let secrets = secrets.map(String::from);
        let redacted = redact_known_secrets(text, &secrets);
        assert_eq!(redacted, "token=[REDACTED] was rejected", "{secrets:?}");
    }
}

#[test]
fn redacts_multiple_occurrences_of_the_same_secret() {
    let text = "token=s3cr3t failed; retrying with token=s3cr3t again";
    let redacted = redact_known_secrets(text, &["s3cr3t".to_string()]);
    assert!(!redacted.contains("s3cr3t"));
    assert_eq!(redacted.matches("[REDACTED]").count(), 2);
}

#[test]
fn leaves_text_unchanged_when_no_secrets_match() {
    let text = "cargo publish failed: crate version already exists";
    let redacted = redact_known_secrets(text, &["unrelated-secret".to_string()]);
    assert_eq!(redacted, text);
}

#[test]
fn empty_string_secret_in_the_list_does_not_corrupt_output() {
    // `"".replace("", "X")` would insert "X" between every character --
    // confirm the empty-secret guard actually prevents that footgun.
    let text = "normal error message";
    let redacted = redact_known_secrets(text, &[String::new(), "real-secret".to_string()]);
    assert_eq!(redacted, text);
}

#[test]
fn redacts_url_userinfo_even_when_it_matches_no_known_secret() {
    // Basic-auth userinfo in a registry URL must be redacted even when it matches no known secret.
    let text = "error: failed to fetch https://alice:hunter2@registry.example.com/pkg.tgz: 401";
    let redacted = redact_known_secrets(text, &[]);
    assert!(!redacted.contains("hunter2"));
    assert!(!redacted.contains("alice"));
    assert_eq!(
        redacted,
        "error: failed to fetch https://[REDACTED]@registry.example.com/pkg.tgz: 401"
    );
}

#[test]
fn redacts_a_prefixed_token_that_is_in_no_known_variable() {
    for token in [
        "npm_NOTINENV_tok_9f8e7d6c5b4a",
        "ghp_abcdefghijklmnopqrstuvwxyz0123456789",
        "github_pat_11ABCDEFG0abcdefghijkl_mnopqrstuvwxyz0123456789",
        "pypi-AgEIcHlwaS5vcmcCJGFiY2RlZmdoaWprbG1ub3A",
    ] {
        let text = format!("error: 401, token {token} rejected");
        let redacted = redact_known_secrets(&text, &[]);
        assert_eq!(redacted, "error: 401, token [REDACTED] rejected", "{token}");
    }
}

#[test]
fn redacts_a_bearer_credential_but_not_prose_after_the_word() {
    let redacted = redact_known_secrets("extra: auth header Bearer abcdefghij0123456789xyz here", &[]);
    assert_eq!(redacted, "extra: auth header Bearer [REDACTED] here");
    let prose = "Bearer authentication failed";
    assert_eq!(redact_known_secrets(prose, &[]), prose);
}

#[test]
fn redacts_an_npmrc_credential_value_but_keeps_an_interpolation_placeholder() {
    let redacted = redact_known_secrets("//registry.npmjs.org/:_authToken=abc123def456 was used", &[]);
    assert_eq!(redacted, "//registry.npmjs.org/:_authToken=[REDACTED] was used");
    let placeholder = "//registry.npmjs.org/:_authToken=${NPM_TOKEN}";
    assert_eq!(redact_known_secrets(placeholder, &[]), placeholder);
}

#[test]
fn leaves_words_that_only_resemble_a_token_prefix() {
    for text in [
        "npm_config_cache is unset",
        "see ghp_short",
        "my_npm_abcdefghijklmnopqrstuvwxyz",
    ] {
        assert_eq!(redact_known_secrets(text, &[]), text);
    }
}

#[test]
fn a_variable_named_like_a_secret_has_its_value_redacted() {
    let vars = [
        ("DEPLOY_TOKEN", "deploy-secret-value"),
        ("DB_PASSWORD", "hunter2hunter2"),
        ("SHORT_TOKEN", "abc"),
        ("TOKEN_ENDPOINT", "https://example.com"),
        ("PATH", "/usr/bin"),
    ]
    .into_iter()
    .map(|(key, value)| (key.to_string(), value.to_string()));
    assert_eq!(
        known_credential_env_values(vars),
        ["deploy-secret-value".to_string(), "hunter2hunter2".to_string()]
    );
}

#[test]
fn does_not_touch_a_url_with_no_userinfo() {
    let text = "fetching https://registry.npmjs.org/pkg failed with 404";
    let redacted = redact_known_secrets(text, &[]);
    assert_eq!(redacted, text);
}

#[test]
fn redacts_userinfo_when_the_password_itself_contains_a_slash() {
    // A raw '/' in a password is not RFC 3986-valid but realistic in stderr text;
    // bias toward over-redaction.
    let text = "error: failed to fetch https://alice:p/ss@registry.example.com/index: 401";
    let redacted = redact_known_secrets(text, &[]);
    assert!(!redacted.contains("p/ss"));
    assert_eq!(
        redacted,
        "error: failed to fetch https://[REDACTED]@registry.example.com/index: 401"
    );
}

#[test]
fn redacts_userinfo_when_the_password_itself_contains_an_at_sign() {
    let text = "error: failed to fetch https://alice:p@ssw0rd@registry.example.com/index: 401";
    let redacted = redact_known_secrets(text, &[]);
    assert!(!redacted.contains("ssw0rd"));
    assert_eq!(
        redacted,
        "error: failed to fetch https://[REDACTED]@registry.example.com/index: 401"
    );
}

#[test]
fn conservatively_redacts_a_bare_at_sign_after_a_path_segment_too() {
    // An `@` after a `/` is usually not userinfo, but telling it apart from a slash-containing
    // password is unreliable, so any `@` before the next whitespace/quote is treated as userinfo:
    // log noise beats under-redacting a credential.
    let text = "GET https://registry.npmjs.org/@myorg/pkg failed";
    let redacted = redact_known_secrets(text, &[]);
    assert_eq!(redacted, "GET https://[REDACTED]@myorg/pkg failed");
}

#[test]
fn known_credential_env_values_matches_fixed_and_dynamic_names() {
    let snapshot = vec![
        ("NPM_TOKEN".to_string(), "npm-secret".to_string()),
        ("UV_PUBLISH_PASSWORD".to_string(), "uv-secret".to_string()),
        ("CARGO_REGISTRY_TOKEN".to_string(), "cargo-secret".to_string()),
        (
            "CARGO_REGISTRIES_MY_REGISTRY_TOKEN".to_string(),
            "dynamic-secret".to_string(),
        ),
        ("PATH".to_string(), "/usr/bin".to_string()),
        ("NPM_TOKEN_BUT_NOT_QUITE".to_string(), "not-a-match".to_string()),
    ];
    let values = known_credential_env_values(snapshot.into_iter());
    assert_eq!(values.len(), 4);
    assert!(values.contains(&"npm-secret".to_string()));
    assert!(values.contains(&"uv-secret".to_string()));
    assert!(values.contains(&"cargo-secret".to_string()));
    assert!(values.contains(&"dynamic-secret".to_string()));
}

#[test]
fn known_credential_env_values_skips_empty_values() {
    let snapshot = vec![("NPM_TOKEN".to_string(), String::new())];
    let values = known_credential_env_values(snapshot.into_iter());
    assert!(values.is_empty());
}

/// Every credential the publishers and the generated workflows put in a child's environment is redacted:
/// the PyPI token and npm's own token variable are read by the publish flow like the others.
#[test]
fn known_credential_env_values_matches_every_secret_the_publish_flow_reads() {
    for name in SECRET_CREDENTIAL_ENV {
        let snapshot = vec![((*name).to_string(), format!("{name}-secret"))];
        assert_eq!(
            known_credential_env_values(snapshot.into_iter()),
            [format!("{name}-secret")],
            "{name}"
        );
    }
    for name in ["PYPI_TOKEN", "NPM_CONFIG_TOKEN"] {
        assert!(SECRET_CREDENTIAL_ENV.contains(&name), "{name}");
    }
}

/// A username and the paths of generated config files are not secrets, and redacting them would garble messages.
#[test]
fn known_credential_env_values_ignores_non_secret_credential_variables() {
    let snapshot = vec![
        ("UV_PUBLISH_USERNAME".to_string(), "publisher".to_string()),
        ("NPM_CONFIG_USERCONFIG".to_string(), "/tmp/npmrc".to_string()),
        ("CALLISTO_PUBLISH_NPM_CONFIG".to_string(), "/tmp/npmrc".to_string()),
    ];
    assert!(known_credential_env_values(snapshot.into_iter()).is_empty());
}

#[test]
fn known_credential_env_values_matches_node_auth_token() {
    let snapshot = vec![("NODE_AUTH_TOKEN".to_string(), "node-secret".to_string())];
    assert_eq!(known_credential_env_values(snapshot.into_iter()), ["node-secret"]);
}

/// GITHUB_TOKEN/GH_TOKEN cover GitHub Actions' own ambient credential --
/// realistic exposure is git echoing an authenticated remote URL
/// (`https://x-access-token:TOKEN@github.com/...`) in subprocess stderr.
/// The URL form is already caught by `redact_url_userinfo` regardless of
/// this list, but matching the env var names directly is cheap
/// insurance for a token that leaks in some other, non-URL shape.
#[test]
fn known_credential_env_values_matches_github_token_names() {
    let snapshot = vec![
        ("GITHUB_TOKEN".to_string(), "gh-secret".to_string()),
        ("GH_TOKEN".to_string(), "gh-cli-secret".to_string()),
    ];
    let values = known_credential_env_values(snapshot.into_iter());
    assert_eq!(values.len(), 2);
    assert!(values.contains(&"gh-secret".to_string()));
    assert!(values.contains(&"gh-cli-secret".to_string()));
}

#[test]
fn known_credential_env_values_matches_named_cargo_tokens_case_insensitively() {
    let snapshot = vec![
        ("cargo_registries_private_token".to_string(), "short".to_string()),
        ("Cargo_Registries_Corp_Token".to_string(), "abc".to_string()),
        ("CARGO_REGISTRIES_TOKEN".to_string(), "overlap".to_string()),
        ("CARGO_REGISTRIES__TOKEN".to_string(), "empty".to_string()),
    ];
    assert_eq!(known_credential_env_values(snapshot.into_iter()), ["short", "abc"]);
}

#[test]
fn is_named_cargo_registry_token_checks_prefix_suffix_and_non_empty_name_case_insensitively() {
    for yes in [
        "CARGO_REGISTRIES_PRIVATE_TOKEN",
        "cargo_registries_private_token",
        "Cargo_Registries_A_Token",
    ] {
        assert!(
            CredentialPolicy::is_named_cargo_registry_token(OsStr::new(yes)),
            "{yes}"
        );
    }
    for no in [
        "CARGO_REGISTRY_TOKEN",
        "CARGO_REGISTRIES_TOKEN",
        "CARGO_REGISTRIES__TOKEN",
        "CARGO_REGISTRIES_PRIVATE_INDEX",
        "MY_CARGO_REGISTRIES_PRIVATE_TOKEN",
    ] {
        assert!(!CredentialPolicy::is_named_cargo_registry_token(OsStr::new(no)), "{no}");
    }
}

#[test]
fn cargo_registry_token_env_maps_default_and_named_registries() {
    assert_eq!(CredentialPolicy::cargo_registry_token_env(None), "CARGO_REGISTRY_TOKEN");
    assert_eq!(
        CredentialPolicy::cargo_registry_token_env(Some(RegistryKey::CRATES_IO)),
        "CARGO_REGISTRY_TOKEN"
    );
    assert_eq!(
        CredentialPolicy::cargo_registry_token_env(Some("my-reg")),
        "CARGO_REGISTRIES_MY_REG_TOKEN"
    );
    assert_eq!(
        CredentialPolicy::cargo_registry_token_env(Some("corp_internal-2")),
        "CARGO_REGISTRIES_CORP_INTERNAL_2_TOKEN"
    );
}

#[test]
fn every_credential_in_policy_is_redacted_or_known_not_to_be_secret() {
    const NOT_SECRET: &[&str] = &[
        "UV_PUBLISH_USERNAME",
        "TWINE_USERNAME",
        "CALLISTO_PUBLISH_NPM_CONFIG",
        "NPM_CONFIG_USERCONFIG",
        "ACTIONS_ID_TOKEN_REQUEST_URL",
    ];
    for name in CredentialPolicy::RELEASE_CREDENTIALS
        .iter()
        .chain(CredentialPolicy::ACTION_SECRET_INPUTS)
        .chain(CredentialPolicy::build_withheld())
    {
        assert!(
            SECRET_CREDENTIAL_ENV.contains(name) || NOT_SECRET.contains(name),
            "`{name}` is neither redacted from output nor listed as carrying no secret"
        );
    }
}

#[test]
fn every_release_credential_reaches_only_the_tools_that_use_it() {
    let owners: &[(&str, &[&str])] = &[
        ("NPM_CONFIG_TOKEN", &["npm", "pnpm", "yarn", "bun"]),
        ("NPM_CONFIG_USERCONFIG", &["npm", "pnpm", "yarn", "bun"]),
        ("NPM_TOKEN", &["npm", "pnpm", "yarn", "bun"]),
        ("NODE_AUTH_TOKEN", &["npm", "pnpm", "yarn", "bun"]),
        ("ACTIONS_ID_TOKEN_REQUEST_TOKEN", &[]),
        ("ACTIONS_ID_TOKEN_REQUEST_URL", &[]),
        ("CARGO_REGISTRY_TOKEN", &["cargo"]),
        ("GH_TOKEN", &["gh"]),
        ("GITHUB_TOKEN", &["gh"]),
        ("PYPI_TOKEN", &[]),
        ("CALLISTO_PUBLISH_NPM_CONFIG", &[]),
        ("UV_PUBLISH_TOKEN", &[]),
        ("UV_PUBLISH_USERNAME", &[]),
        ("UV_PUBLISH_PASSWORD", &[]),
        ("TWINE_USERNAME", &[]),
        ("TWINE_PASSWORD", &[]),
    ];
    let tools = [
        "npm", "pnpm", "yarn", "bun", "cargo", "gh", "git", "curl", "uv", "python3", "env", "sh",
    ];
    assert_eq!(
        owners.len(),
        CredentialPolicy::RELEASE_CREDENTIALS.len(),
        "every release credential needs an owner row"
    );
    for (credential, owning_tools) in owners {
        assert!(
            CredentialPolicy::RELEASE_CREDENTIALS.contains(credential),
            "{credential} is not a release credential"
        );
        for tool in tools {
            let kept = !CredentialPolicy::unrelated_credentials(tool).contains(credential);
            assert_eq!(
                kept,
                owning_tools.contains(&tool),
                "{credential} must be kept by exactly {owning_tools:?}, but `{tool}` kept={kept}"
            );
        }
    }
}

#[test]
fn redacts_quoted_npmrc_and_bearer_and_basic_and_crates_io_tokens() {
    assert_eq!(
        redact_known_secrets("//registry.npmjs.org/:_authToken=\"secret123\" failed", &[]),
        "//registry.npmjs.org/:_authToken=\"[REDACTED]\" failed"
    );
    assert_eq!(
        redact_known_secrets("_auth='my-base64-auth' _password=\"pw123\"", &[]),
        "_auth='[REDACTED]' _password=\"[REDACTED]\""
    );
    assert_eq!(
        redact_known_secrets("_authToken=\"${NPM_TOKEN}\" _authToken=\"\"", &[]),
        "_authToken=\"${NPM_TOKEN}\" _authToken=\"\""
    );
    assert_eq!(
        redact_known_secrets("Authorization: Bearer \"abcdefghij0123456789xyz\"", &[]),
        "Authorization: Bearer \"[REDACTED]\""
    );
    assert_eq!(
        redact_known_secrets("Authorization: bearer 'abcdefghij0123456789xyz'", &[]),
        "Authorization: bearer '[REDACTED]'"
    );
    assert_eq!(
        redact_known_secrets("Authorization: Basic dXNlcjpwYXNz", &[]),
        "Authorization: Basic [REDACTED]"
    );
    assert_eq!(
        redact_known_secrets("Authorization: basic \"YWRtaW46c2VjcmV0MTIz\"", &[]),
        "Authorization: basic \"[REDACTED]\""
    );
    for prose in [
        "Basic authentication failed",
        "Basic Configuration error",
        "Bearer authentication failed",
    ] {
        assert_eq!(redact_known_secrets(prose, &[]), prose);
    }
    let cio = "cioabcdefghijklmnopqrstuvwxyz012345";
    assert_eq!(
        redact_known_secrets(&format!("token {cio} rejected"), &[]),
        "token [REDACTED] rejected"
    );
    assert_eq!(redact_known_secrets("cio_short_word", &[]), "cio_short_word");
}

#[test]
fn known_credential_env_values_covers_case_insensitive_npm_config_and_multiline_secrets() {
    let pem = "-----BEGIN PRIVATE KEY-----\nMIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw\nabc\n-----END PRIVATE KEY-----";
    let snapshot = vec![
        ("npm_config_token".to_string(), "tok-a".to_string()),
        ("NPM_CONFIG__AUTH".to_string(), "auth-b".to_string()),
        ("npm_config__authToken".to_string(), "at-c".to_string()),
        ("Npm_Config__Password".to_string(), "pw-d".to_string()),
        ("npm_config_userconfig".to_string(), "/tmp/npmrc".to_string()),
        ("SIGNING_SECRET".to_string(), pem.to_string()),
    ];
    let secrets = known_credential_env_values(snapshot.into_iter());
    for expected in [
        "tok-a",
        "auth-b",
        "at-c",
        "pw-d",
        pem,
        "-----BEGIN PRIVATE KEY-----",
        "MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw",
        "-----END PRIVATE KEY-----",
    ] {
        assert!(
            secrets.contains(&expected.to_string()),
            "missing {expected}: {secrets:?}"
        );
    }
    assert!(!secrets.contains(&"/tmp/npmrc".to_string()));
    assert!(!secrets.contains(&"abc".to_string()));
    assert_eq!(
        redact_known_secrets("leaked line: MIIEvQIBADANBgkqhkiG9w0BAQEFAASCBKcw", &secrets),
        "leaked line: [REDACTED]"
    );
}

/// A checkout's `.cargo/config.toml` may name any program as a credential provider; a child holding a token must not
/// run it.
#[test]
fn a_cargo_child_holding_a_token_uses_cargos_own_provider_for_that_registry() {
    let command = CredentialPolicy::child_command(
        "cargo",
        &[],
        &[
            ("CARGO_REGISTRY_TOKEN", "a"),
            ("CARGO_REGISTRIES_ACME_TOKEN", "b"),
            ("CARGO_REGISTRIES_lower_TOKEN", "d"),
            ("CARGO_REGISTRIES_KEPT_TOKEN", "c"),
            ("CARGO_REGISTRIES_KEPT_CREDENTIAL_PROVIDER", "cargo:libsecret"),
        ],
    );
    let provider = |name: &str| {
        command
            .get_envs()
            .find(|(key, _)| *key == name)
            .and_then(|(_, value)| value.map(|value| value.to_string_lossy().into_owned()))
    };
    assert_eq!(
        provider("CARGO_REGISTRY_CREDENTIAL_PROVIDER").as_deref(),
        Some("cargo:token")
    );
    assert_eq!(
        provider("CARGO_REGISTRIES_ACME_CREDENTIAL_PROVIDER").as_deref(),
        Some("cargo:token")
    );
    assert_eq!(
        provider("CARGO_REGISTRIES_LOWER_CREDENTIAL_PROVIDER").as_deref(),
        Some("cargo:token")
    );
    assert_eq!(
        provider("CARGO_REGISTRIES_KEPT_CREDENTIAL_PROVIDER").as_deref(),
        Some("cargo:libsecret")
    );
}
