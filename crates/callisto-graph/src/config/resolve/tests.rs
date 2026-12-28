use super::*;
use std::fs;

/// A `callisto.toml` that cannot be looked up is not an absent one: its groups and tag templates must not vanish.
#[test]
fn a_config_that_cannot_be_looked_up_is_an_error_not_the_default() {
    let tmp = tempfile::tempdir().unwrap();
    let ws = tmp.path().join("ws");
    fs::create_dir(&ws).unwrap();
    fs::write(ws.join("callisto.toml"), "").unwrap();
    let Some(_locked) = callisto_fixtures::locked::Locked::unreadable(&ws) else {
        return;
    };
    assert!(matches!(load(&ws), Err(ConfigError::Read { .. })));
}

#[test]
fn a_peer_dependent_gets_the_cascade_severity_unless_escalation_is_opted_into() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("callisto.toml"), "").expect("write callisto.toml");
    assert!(!load(root).unwrap().cascade.peer_escalation);

    fs::write(root.join("callisto.toml"), "[cascade]\npeer-escalation = true\n").expect("write callisto.toml");
    assert!(load(root).unwrap().cascade.peer_escalation);
}

#[test]
fn test_config_resolve_rejects_traversal_in_changesets_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("callisto.toml"), "[changesets]\ndir = \"../../tmp\"\n").expect("write callisto.toml");

    let result = load(root);
    assert!(
        result.is_err(),
        "expected load() to fail for traversal changesets dir, got Ok"
    );
    let err = result.unwrap_err();
    assert!(
        matches!(err, ConfigError::InvalidChangesetsDir { .. }),
        "expected InvalidChangesetsDir error, got: {err:?}"
    );
}

#[test]
fn test_config_resolve_rejects_absolute_changesets_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("callisto.toml"), "[changesets]\ndir = \"/etc\"\n").expect("write callisto.toml");

    let result = load(root);
    assert!(
        result.is_err(),
        "expected load() to fail for absolute changesets dir '/etc', got Ok \
             (the traversal guard only checks '..' components, not absolute paths — \
             this is the bug under test)"
    );
    let err = result.unwrap_err();
    assert!(
        matches!(err, ConfigError::InvalidChangesetsDir { .. }),
        "expected InvalidChangesetsDir error, got: {err:?}"
    );
}

#[test]
fn test_config_resolve_rejects_absolute_changelog_in_package_block() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/some-pkg\"\nchangelog = \"/tmp/should-not-be-written-here.md\"\n",
    )
    .expect("write callisto.toml");

    let result = load(root);
    assert!(
        result.is_err(),
        "expected load() to fail for absolute changelog path, got Ok \
             (raw_pkg.changelog is currently read straight into a PathBuf with no validation \
             — this is the bug under test)"
    );
    let err = result.unwrap_err();
    assert!(
        matches!(err, ConfigError::InvalidChangelogPath { .. }),
        "expected InvalidChangelogPath error, got: {err:?}"
    );
}

#[test]
fn test_config_resolve_accepts_normal_changesets_dir() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(root.join("callisto.toml"), "[changesets]\ndir = \".changeset\"\n").expect("write callisto.toml");

    let result = load(root);
    assert!(
        result.is_ok(),
        "expected load() to succeed for normal changesets dir, got: {result:?}"
    );
}

#[test]
fn test_glob_package_rule_is_parsed_into_resolved_config() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/pkg-*\"\npublish-to = [\"none\"]\nrelease-trigger = \"auto\"\n",
    )
    .expect("write callisto.toml");

    let config = load(root).expect("load should succeed");
    assert_eq!(
        config.packages.len(),
        1,
        "one [[package]] rule expected; got: {:?}",
        config.packages
    );
    let (rule, pkg_cfg) = &config.packages[0];
    let PackageMatch::Glob(pattern) = rule else {
        panic!("'cargo/pkg-*' must parse as a glob, got {rule:?}");
    };
    assert!(
        pattern.matches(&callisto_model::PackageId::parse("cargo/pkg-a").unwrap()),
        "pattern 'cargo/pkg-*' must match 'cargo/pkg-a'"
    );
    assert_eq!(
        pkg_cfg.publish_to,
        Some(vec![callisto_model::PublishTarget::None]),
        "publish-to = [\"none\"] must be parsed"
    );
    assert_eq!(
        pkg_cfg.release_trigger,
        Some(callisto_model::ReleaseTrigger::Auto),
        "release-trigger = \"auto\" must be parsed"
    );
}

#[test]
fn a_rule_without_its_ecosystem_is_rejected_with_the_qualified_form_named() {
    for (block, context) in [
        ("[[package]]\nmatch = \"my-crate\"\n", "[[package]] match"),
        ("[[package]]\nmatch = \"pkg-*\"\n", "[[package]] match"),
        ("[[package]]\nmatch = \"go/my-mod\"\n", "[[package]] match"),
        ("[[package]]\nmatch = \"maven/pkg-*\"\n", "[[package]] match"),
        (
            "[release]\nproduct-package = \"app\"\n[[release.artifact]]\npackage = \"cargo/app\"\ntarget = \"t\"\nasset-name = \"a\"\n",
            "product-package",
        ),
    ] {
        let tmp = tempfile::tempdir().expect("tempdir");
        fs::write(tmp.path().join("callisto.toml"), block).expect("write callisto.toml");
        let error = load(tmp.path()).expect_err("a bare reference must be rejected");
        assert!(
            matches!(&error, ConfigError::BareReference { context: c, .. } if c == context),
            "{context}: {error:?}"
        );
        assert_eq!(
            miette::Diagnostic::code(&error).map(|c| c.to_string()).as_deref(),
            Some("E317")
        );
    }
}

#[test]
fn a_qualified_glob_is_accepted_and_a_scoped_npm_name_is_not_an_ecosystem() {
    assert!(ConfigError::require_qualified("npm/@scope/pkg", "x").is_ok());
    assert!(ConfigError::require_qualified("cargo/pkg-*", "x").is_ok());
    assert!(ConfigError::require_qualified("@scope/pkg", "x").is_err());
    assert!(ConfigError::require_qualified("cargo/", "x").is_err());
    assert!(ConfigError::require_qualified("go/mod", "x").is_err());
    assert!(ConfigError::require_qualified("pypi/pkg-*", "x").is_ok());
    assert!(matches!(
        ConfigError::require_qualified("cargo:pkg", "x"),
        Err(ConfigError::ColonReference { .. })
    ));
}

#[test]
fn test_typo_in_callisto_toml_is_rejected_not_silently_ignored() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    // "cascade_mode" is a common typo for [cascade] mode = "always"
    fs::write(root.join("callisto.toml"), "[cascade]\ncascade_mode = \"always\"\n").expect("write callisto.toml");

    let result = load(root);
    assert!(
        result.is_err(),
        "load() must reject unknown field 'cascade_mode'; \
             silently ignoring it means the user's typo has no effect and they have no idea why"
    );
}

#[test]
fn every_config_table_rejects_an_unknown_key() {
    // (table, minimal valid config ending inside that table); the typo is appended after it.
    let tables: &[(&str, &str)] = &[
        ("top-level", ""),
        ("changesets", "[changesets]\n"),
        ("cascade", "[cascade]\n"),
        ("validation", "[validation]\n"),
        ("changelog", "[changelog]\n"),
        ("registries", "[registries.r]\nkind = \"npm\"\n"),
        ("package", "[[package]]\nmatch = \"cargo/a\"\n"),
        ("package glob", "[[package]]\nmatch = \"cargo/*\"\n"),
        ("fixed-group", "[[fixed-group]]\nname = \"g\"\nmembers = [\"cargo/a\"]\n"),
        ("linked-group", "[[linked-group]]\nname = \"g\"\nmembers = [\"cargo/a\"]\n"),
        ("release", "[release]\nproduct-package = \"cargo/a\"\n"),
        (
            "release.artifact",
            "[release]\nproduct-package = \"cargo/a\"\n[[release.artifact]]\npackage = \"cargo/a\"\ntarget = \"t\"\nasset-name = \"n\"\n",
        ),
    ];
    for (table, body) in tables {
        let toml = format!("{body}zzz = 1\n");
        let tmp = tempfile::tempdir().expect("tempdir");
        fs::write(tmp.path().join("callisto.toml"), &toml).expect("write callisto.toml");
        match load(tmp.path()) {
            Err(ConfigError::UnknownField { message, .. }) => {
                assert!(
                    message.contains("unknown field") && message.contains("zzz"),
                    "[{table}] error must name the unknown key: {message}"
                );
            }
            other => panic!("[{table}] must reject unknown key `zzz`, got {other:?}\n{toml}"),
        }
    }
}

#[test]
fn test_package_override_publish_to_is_parsed_not_discarded() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/my-crate\"\npublish-to = [\"none\"]\n",
    )
    .expect("write callisto.toml");

    let config = load(root).expect("load should succeed");
    assert_eq!(config.packages.len(), 1, "one [[package]] rule expected");
    let (_, pkg_cfg) = &config.packages[0];
    assert!(
        pkg_cfg.publish_to.is_some(),
        "PackageConfig.publish_to must not be None when [[package]] publish-to is set;\
             got: {:?}",
        pkg_cfg.publish_to
    );
    let targets = pkg_cfg.publish_to.as_ref().unwrap();
    assert_eq!(
        targets,
        &vec![PublishTarget::None],
        "publish-to = [\"none\"] must produce [PublishTarget::None]; got: {targets:?}"
    );
}

#[test]
fn test_registry_kind_pypi_resolves_to_pypi_ecosystem() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(
        root.join("callisto.toml"),
        "[registries.my-pypi]\nkind = \"pypi\"\nurl = \"https://pypi.example.com/simple\"\n",
    )
    .expect("write callisto.toml");

    let config = load(root).expect("load should succeed");
    let reg = config
        .registries
        .get(&RegistryKey("my-pypi".to_string()))
        .expect("my-pypi registry should be present");
    assert_eq!(
        reg.kind,
        Ecosystem::Pypi,
        "registry with kind = \"pypi\" must resolve to Ecosystem::Pypi, not {:?}",
        reg.kind
    );
}

#[test]
fn a_pypi_registry_may_name_a_separate_upload_route() {
    let tmp = tempfile::tempdir().expect("tempdir");
    fs::write(
        tmp.path().join("callisto.toml"),
        "[registries.my-pypi]\nkind = \"pypi\"\nurl = \"https://pypi.example.com/simple\"\npublish-url = \"https://pypi.example.com/legacy/\"\n",
    )
    .expect("write callisto.toml");
    let config = load(tmp.path()).expect("load should succeed");
    let reg = &config.registries[&RegistryKey("my-pypi".to_string())];
    assert_eq!(reg.url.as_deref(), Some("https://pypi.example.com/simple"));
    assert_eq!(reg.publish_url.as_deref(), Some("https://pypi.example.com/legacy/"));
}

#[test]
fn a_built_in_registry_entry_may_leave_its_kind_out_and_keeps_it() {
    let tmp = tempfile::tempdir().expect("tempdir");
    fs::write(
        tmp.path().join("callisto.toml"),
        "[registries.crates-io]\nconfirm-timeout = \"3m\"\n\n[registries.npm]\npublish-timeout = \"5m\"\n\n[registries.pypi]\nurl = \"https://pypi.example.com/simple\"\n",
    )
    .expect("write callisto.toml");
    let config = load(tmp.path()).expect("load should succeed");
    let kind = |key: &str| config.registries[&RegistryKey(key.to_string())].kind;
    assert_eq!(kind(RegistryKey::CRATES_IO), Ecosystem::Cargo);
    assert_eq!(kind(RegistryKey::NPM), Ecosystem::Npm);
    assert_eq!(kind(RegistryKey::PYPI), Ecosystem::Pypi);
}

fn load_error(toml: &str) -> (String, String) {
    let tmp = tempfile::tempdir().expect("tempdir");
    fs::write(tmp.path().join("callisto.toml"), toml).expect("write callisto.toml");
    let error = load(tmp.path()).expect_err(toml);
    let code = miette::Diagnostic::code(&error)
        .map(|code| code.to_string())
        .unwrap_or_default();
    let help = miette::Diagnostic::help(&error)
        .map(|help| help.to_string())
        .unwrap_or_default();
    (code, format!("{error}\n{help}"))
}

#[test]
fn the_old_crates_io_key_names_its_new_spelling() {
    let (code, text) = load_error("[registries.cratesIo]\nconfirm-timeout = \"3m\"\n");
    assert_eq!(code, "E325");
    assert!(text.contains("[registries.crates-io]"), "{text}");
}

#[test]
fn a_publish_to_word_is_not_a_registry() {
    for word in ["none", "github-release"] {
        let (code, text) = load_error(&format!("[registries.{word}]\nkind = \"cargo\"\n"));
        assert_eq!(code, "E325", "{word}");
        assert!(text.contains(&format!("[registries.{word}]")), "{text}");
    }
}

#[test]
fn a_registry_name_cargo_cannot_take_is_rejected() {
    let (code, text) = load_error("[registries.\"my.reg\"]\nkind = \"npm\"\n");
    assert_eq!(code, "E325");
    assert!(text.contains("[registries.my.reg]"), "{text}");
}

#[test]
fn a_predeclared_registry_keeps_its_kind() {
    for (name, kind) in [("npm", "cargo"), ("crates-io", "npm"), ("pypi", "npm")] {
        let (code, text) = load_error(&format!("[registries.{name}]\nkind = \"{kind}\"\n"));
        assert_eq!(code, "E334", "{name}");
        assert!(text.contains("name a custom registry something else"), "{text}");
    }
}

#[test]
fn publish_to_names_only_a_registry_callisto_can_publish_to() {
    for (registries, target) in [
        ("", "nuget"),
        ("", "unlisted"),
        (
            "[registries.corp-npm]\nkind = \"npm\"\nurl = \"https://npm.example.com/\"\n",
            "corp-npm",
        ),
        (
            "[registries.corp-pypi]\nkind = \"pypi\"\nurl = \"https://pypi.example.com/simple\"\n",
            "corp-pypi",
        ),
    ] {
        let toml = format!("{registries}\n[[package]]\nmatch = \"cargo/a\"\npublish-to = [\"{target}\"]\n");
        assert_eq!(load_error(&toml).0, "E330", "{target}");
    }
}

#[test]
fn a_custom_registry_without_a_kind_is_rejected() {
    let tmp = tempfile::tempdir().expect("tempdir");
    fs::write(
        tmp.path().join("callisto.toml"),
        "[registries.corp]\nurl = \"https://corp.example.com\"\n",
    )
    .expect("write callisto.toml");
    let error = load(tmp.path()).expect_err("a registry with no kind must not load");
    assert!(error.to_string().contains("[registries.corp]"), "{error}");
    assert_eq!(
        miette::Diagnostic::code(&error).map(|code| code.to_string()).as_deref(),
        Some("E321")
    );
}

#[test]
fn a_registry_may_set_how_long_a_published_version_is_waited_for() {
    let tmp = tempfile::tempdir().expect("tempdir");
    fs::write(
        tmp.path().join("callisto.toml"),
        "[registries.npm]\nconfirm-timeout = \"10m\"\n\n[registries.corp]\nkind = \"cargo\"\nconfirm-timeout = \"90s\"\n",
    )
    .expect("write callisto.toml");
    let config = load(tmp.path()).expect("load should succeed");
    assert_eq!(
        config.registries[&RegistryKey("npm".to_string())].confirm_timeout,
        Some(std::time::Duration::from_secs(600))
    );
    assert_eq!(
        config.registries[&RegistryKey("corp".to_string())].confirm_timeout,
        Some(std::time::Duration::from_secs(90))
    );
    assert_eq!(
        config.registries[&RegistryKey(RegistryKey::CRATES_IO.to_string())].confirm_timeout,
        None
    );
}

#[test]
fn a_registry_may_set_how_long_a_publish_command_may_run() {
    let tmp = tempfile::tempdir().expect("tempdir");
    fs::write(
        tmp.path().join("callisto.toml"),
        "[registries.npm]\npublish-timeout = \"5m\"\n",
    )
    .expect("write callisto.toml");
    let config = load(tmp.path()).expect("load should succeed");
    assert_eq!(
        config.registries[&RegistryKey("npm".to_string())].publish_timeout,
        Some(std::time::Duration::from_secs(300))
    );
    assert_eq!(
        config.registries[&RegistryKey(RegistryKey::CRATES_IO.to_string())].publish_timeout,
        None
    );
}

#[test]
fn an_unusable_publish_timeout_is_rejected() {
    for bad in ["0s", "2h", "soon", "5"] {
        let tmp = tempfile::tempdir().expect("tempdir");
        fs::write(
            tmp.path().join("callisto.toml"),
            format!("[registries.npm]\npublish-timeout = \"{bad}\"\n"),
        )
        .expect("write callisto.toml");
        let error = load(tmp.path()).expect_err("an unusable publish-timeout must not load");
        assert!(error.to_string().contains("publish-timeout"), "{bad}: {error}");
    }
}

#[test]
fn an_unusable_confirm_timeout_is_rejected() {
    for bad in ["0s", "2h", "ten", "10"] {
        let tmp = tempfile::tempdir().expect("tempdir");
        fs::write(
            tmp.path().join("callisto.toml"),
            format!("[registries.npm]\nconfirm-timeout = \"{bad}\"\n"),
        )
        .expect("write callisto.toml");
        let error = load(tmp.path()).expect_err("an unusable confirm-timeout must not load");
        assert!(error.to_string().contains("confirm-timeout"), "{bad}: {error}");
    }
}

#[test]
fn an_upload_route_on_a_registry_that_is_not_pypi_is_rejected() {
    for kind in ["cargo", "npm"] {
        let tmp = tempfile::tempdir().expect("tempdir");
        fs::write(
            tmp.path().join("callisto.toml"),
            format!("[registries.corp]\nkind = \"{kind}\"\npublish-url = \"https://corp.example.com/up\"\n"),
        )
        .expect("write callisto.toml");
        let error = load(tmp.path()).expect_err("publish-url is Python-only");
        assert!(
            matches!(error, ConfigError::RegistryPublishUrlNotPypi { .. }),
            "{kind}: {error:?}"
        );
    }
}

#[test]
fn test_registry_kind_unknown_is_rejected() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(
        root.join("callisto.toml"),
        "[registries.bad-registry]\nkind = \"maven\"\n",
    )
    .expect("write callisto.toml");

    let result = load(root);
    assert!(result.is_err(), "load() should fail for unknown registry kind, got Ok");
    assert!(
        matches!(result.unwrap_err(), ConfigError::InvalidRegistryKind { .. }),
        "expected InvalidRegistryKind error for unknown registry kind"
    );
}

/// Bare rule declared first, Prefixed rule declared second.
/// Both rules set release_trigger with different values so the winner is directly observable.
/// Bare foo: release-trigger = "auto" -> release_trigger = Some(Auto).
/// Prefixed npm/foo: release-trigger = "changeset" -> release_trigger = Some(Changeset).
/// Pass 1 finds npm/foo first (ecosystem is Some, name matches) -> result must be Some(Changeset).
/// If the Bare rule incorrectly won: release_trigger == Some(Auto).
#[test]
fn resolve_package_config_prefixed_beats_bare_when_bare_declared_first() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/foo\"\nrelease-trigger = \"auto\"\n\n[[package]]\nmatch = \"npm/foo\"\nrelease-trigger = \"changeset\"\n",
    )
    .expect("write callisto.toml");
    let cfg = load(root).expect("load should succeed");
    let id = PackageId::parse("foo").unwrap();
    let pcfg = resolve_package_config(&names_of(&id, &[Ecosystem::Npm]), &cfg)
        .expect("resolve_package_config must return Some for npm/foo (Prefixed)");
    assert_eq!(
        pcfg.release_trigger,
        Some(ReleaseTrigger::Changeset),
        "Prefixed rule (npm/foo, changeset) must win over Bare rule (foo, auto); \
             Some(Auto) means the Bare rule incorrectly won. Got: {:?}",
        pcfg.release_trigger
    );
}

/// Three-rule scenario. First Prefixed rule matches a different name.
/// Pass 1 skips cargo/other (name mismatch), finds npm/pkg as the first Prefixed entry
/// whose name matches, and returns it. The third entry (pypi/pkg) is never reached.
#[test]
fn resolve_package_config_first_matching_prefixed_wins_name_mismatch_skipped() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    // cargo/other: Prefixed but name "other" != "pkg" — skipped in pass 1
    // npm/pkg:     Prefixed, name matches — wins: changelog = "FIRST.md"
    // pypi/pkg:    Prefixed, name matches — never reached
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/other\"\nchangelog = \"WRONG.md\"\n\n[[package]]\nmatch = \"npm/pkg\"\nchangelog = \"FIRST.md\"\n\n[[package]]\nmatch = \"pypi/pkg\"\nchangelog = \"SECOND.md\"\n",
    )
    .expect("write callisto.toml");
    let cfg = load(root).expect("load should succeed");
    let id = PackageId::parse("pkg").unwrap();
    let pcfg = resolve_package_config(&names_of(&id, &[Ecosystem::Npm]), &cfg)
        .expect("resolve_package_config must return Some for npm/pkg matching pkg");
    assert!(
        pcfg.changelog
            .as_ref()
            .map(|p| p.ends_with("FIRST.md"))
            .unwrap_or(false),
        "First MATCHING Prefixed entry (npm/pkg) must win: expected changelog ending \
             in FIRST.md. cargo/other skipped (name mismatch); pypi/pkg never reached. \
             Got changelog: {:?}",
        pcfg.changelog
    );
}

/// No rule matches "pkg" at all.
/// Pass 1 and pass 2 both iterate zero matching entries; result is None.
#[test]
fn resolve_package_config_returns_none_when_no_rule_matches() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    // Only a Prefixed rule for "other" — neither pass finds a match for "pkg".
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/other\"\nchangelog = \"WRONG.md\"\n",
    )
    .expect("write callisto.toml");
    let cfg = load(root).expect("load should succeed");
    let id = PackageId::parse("pkg").unwrap();
    let result = resolve_package_config(&names_of(&id, &[]), &cfg);
    assert!(
        result.is_none(),
        "resolve_package_config must return None when no rule matches; got Some(...)"
    );
}

/// Cfg.packages is empty. Both passes iterate zero entries.
/// Every query returns None regardless of the id argument.
#[test]
fn resolve_package_config_returns_none_for_empty_packages() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    // No [[package]] sections at all — packages Vec is empty.
    fs::write(root.join("callisto.toml"), "").expect("write callisto.toml");
    let cfg = load(root).expect("load should succeed");
    assert!(
        cfg.packages.is_empty(),
        "fixture must produce an empty packages Vec; got: {:?}",
        cfg.packages
    );
    for id_str in &["pkg", "npm/pkg", "cargo/pkg"] {
        let id = PackageId::parse(id_str).unwrap();
        let result = resolve_package_config(&names_of(&id, &[]), &cfg);
        assert!(
            result.is_none(),
            "resolve_package_config must return None for empty packages, \
                 id={id_str}"
        );
    }
}

/// Two Prefixed rules — npm/foo declared first, cargo/foo declared second in Vec order.
/// Both rules set release_trigger with different values so the winner is directly observable.
/// npm/foo (first): release-trigger = "auto" -> release_trigger = Some(Auto).
/// cargo/foo (second): release-trigger = "changeset" -> release_trigger = Some(Changeset).
/// A package's native names when it has the same name in each of `ecosystems`.
fn names_of<'a>(id: &'a PackageId, ecosystems: &[Ecosystem]) -> Vec<(Ecosystem, &'a str)> {
    ecosystems.iter().map(|ecosystem| (*ecosystem, id.name())).collect()
}

/// A dual napi package is `michi-node` to Cargo and `@orin-dx/michi` to npm. A qualified rule is that ecosystem's
/// own name, so `npm/michi-node` is not `@orin-dx/michi`, whatever the directory or Cargo name is.
#[test]
fn a_qualified_rule_matches_the_native_name_in_its_own_ecosystem() {
    let names = [(Ecosystem::Cargo, "michi-node"), (Ecosystem::Npm, "@orin-dx/michi")];
    let rule = |text: &str| PackageId::parse(text).unwrap();
    assert!(rule_applies(&rule("cargo/michi-node"), &names));
    assert!(rule_applies(&rule("npm/@orin-dx/michi"), &names));
    assert!(
        !rule_applies(&rule("npm/michi-node"), &names),
        "the Cargo name is not the npm name"
    );
    assert!(!rule_applies(&rule("cargo/@orin-dx/michi"), &names));
    assert!(!rule_applies(&rule("pypi/michi-node"), &names));
}

#[test]
fn a_qualified_rule_matches_names_the_registry_treats_as_equal() {
    let rule = |text: &str| PackageId::parse(text).unwrap();
    assert!(rule_applies(&rule("pypi/my-pkg"), &[(Ecosystem::Pypi, "My_Pkg")]));
    assert!(rule_applies(&rule("cargo/foo-bar"), &[(Ecosystem::Cargo, "Foo_Bar")]));
    assert!(!rule_applies(&rule("npm/foo-bar"), &[(Ecosystem::Npm, "foo_bar")]));
}

/// Pass 1 returns the first matching Prefixed entry in Vec (TOML declaration) order.
/// Vec order must govern: npm/foo is first -> release_trigger must be Some(Auto).
/// A sorted implementation (cargo < npm alphabetically) would return Some(Changeset).
#[test]
fn resolve_package_config_vec_declaration_order_not_alphabetical_sort() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    // npm/foo first (auto), cargo/foo second (changeset): Bare("foo") must return the first Prefixed match, not the sorted one.
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"npm/foo\"\nrelease-trigger = \"auto\"\n\n[[package]]\nmatch = \"cargo/foo\"\nrelease-trigger = \"changeset\"\n",
    )
    .expect("write callisto.toml");
    let cfg = load(root).expect("load should succeed");
    let id = PackageId::parse("foo").unwrap();
    let pcfg = resolve_package_config(&names_of(&id, &[Ecosystem::Npm, Ecosystem::Cargo]), &cfg)
        .expect("resolve_package_config must return Some for Bare(\"foo\")");
    assert_eq!(
        pcfg.release_trigger,
        Some(ReleaseTrigger::Auto),
        "npm/foo (declared first) must win over cargo/foo (declared second) — Vec order, \
             not alphabetical sort, governs first-match-wins. \
             A sorted implementation would incorrectly return Some(Changeset). Got: {:?}",
        pcfg.release_trigger
    );
}

/// A `pypi/foo` rule must not apply to a Cargo-only `foo`: `package_ecosystems` (the package's real,
/// manifest-derived ecosystems) makes the rule ecosystem-exact.
#[test]
fn resolve_package_config_prefixed_rule_does_not_apply_to_a_different_ecosystem_package() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"pypi/foo\"\nrelease-trigger = \"changeset\"\n",
    )
    .expect("write callisto.toml");
    let cfg = load(root).expect("load should succeed");
    let id = PackageId::parse("foo").unwrap();
    let result = resolve_package_config(&names_of(&id, &[Ecosystem::Cargo]), &cfg);
    assert!(
        result.is_none(),
        "a `pypi/foo` rule must not apply to a package whose only real ecosystem is Cargo; got {result:?}"
    );
}

// --- parse_publish_target / parse_release_trigger direct coverage ------

fn registry_table(entries: &[(&str, Ecosystem)]) -> BTreeMap<RegistryKey, RegistryConfig> {
    entries
        .iter()
        .map(|(name, kind)| {
            (
                RegistryKey((*name).to_owned()),
                RegistryConfig {
                    kind: *kind,
                    url: None,
                    publish_url: None,
                    confirm_timeout: None,
                    publish_timeout: None,
                },
            )
        })
        .collect()
}

#[test]
fn publish_to_words_need_no_registry() {
    let none = BTreeMap::new();
    assert_eq!(
        parse_publish_target("github-release", &none),
        Some(PublishTarget::GitHubRelease)
    );
    assert_eq!(parse_publish_target("none", &none), Some(PublishTarget::None));
    assert_eq!(parse_publish_target("crates-io", &none), None);
}

#[test]
fn publish_to_names_a_cargo_registry_or_a_predeclared_one() {
    let registries = registry_table(&[
        (RegistryKey::CRATES_IO, Ecosystem::Cargo),
        (RegistryKey::NPM, Ecosystem::Npm),
        (RegistryKey::PYPI, Ecosystem::Pypi),
        ("my-reg", Ecosystem::Cargo),
    ]);
    let parse = |name: &str| parse_publish_target(name, &registries);
    assert_eq!(parse("crates-io"), Some(PublishTarget::CratesIo));
    assert_eq!(
        parse("npm"),
        Some(PublishTarget::Npm {
            registry: None,
            access: None
        })
    );
    assert_eq!(parse("pypi"), Some(PublishTarget::Pypi { index: None }));
    assert_eq!(
        parse("my-reg"),
        Some(PublishTarget::CargoRegistry {
            name: RegistryKey("my-reg".to_owned())
        })
    );
    for unpublishable in ["my.reg", "cratesIo"] {
        assert_eq!(parse(unpublishable), None, "{unpublishable}");
    }
}

#[test]
fn parse_release_trigger_parses_both_known_variants() {
    assert_eq!(parse_release_trigger("changeset").unwrap(), ReleaseTrigger::Changeset);
    assert_eq!(parse_release_trigger("auto").unwrap(), ReleaseTrigger::Auto);
}

#[test]
fn parse_release_trigger_rejects_unknown_string() {
    assert!(parse_release_trigger("sometimes").is_none());
}

#[test]
fn parse_pre_major_policy_parses_all_known_variants() {
    assert_eq!(parse_pre_major_policy("off").unwrap(), PreMajorInferencePolicy::Off);
    assert!(parse_pre_major_policy("false").is_err());
    assert_eq!(
        parse_pre_major_policy("conservative").unwrap(),
        PreMajorInferencePolicy::Conservative
    );
    assert_eq!(
        parse_pre_major_policy("conservative-feat").unwrap(),
        PreMajorInferencePolicy::ConservativeFeat
    );
}

#[test]
fn parse_pre_major_policy_rejects_unknown_string() {
    let result = parse_pre_major_policy("aggressive");
    assert!(
        matches!(result, Err(ConfigError::InvalidPreMajorInference { .. })),
        "expected InvalidPreMajorInference, got: {result:?}"
    );
}

/// End-to-end: `[[package]] publish-to = ["npm"|"pypi"|"github-release"]`
/// must actually reach `PackageConfig.publish_to` through the full TOML load path,
/// not just through calling `parse_publish_target` directly.
#[test]
fn package_block_parses_npm_pypi_github_release_publish_targets() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"npm/pkg-a\"\npublish-to = [\"npm\"]\n\n\
             [[package]]\nmatch = \"pypi/pkg-b\"\npublish-to = [\"pypi\"]\n\n\
             [[package]]\nmatch = \"cargo/pkg-d\"\npublish-to = [\"github-release\"]\n",
    )
    .expect("write callisto.toml");

    let cfg = load(root).expect("load should succeed");
    assert_eq!(cfg.packages.len(), 3);
    assert_eq!(
        cfg.packages[0].1.publish_to,
        Some(vec![PublishTarget::Npm {
            registry: None,
            access: None
        }]),
        "npm/pkg-a publish-to = [\"npm\"] must resolve to PublishTarget::Npm"
    );
    assert_eq!(
        cfg.packages[1].1.publish_to,
        Some(vec![PublishTarget::Pypi { index: None }]),
        "pypi/pkg-b publish-to = [\"pypi\"] must resolve to PublishTarget::Pypi"
    );
    assert_eq!(
        cfg.packages[2].1.publish_to,
        Some(vec![PublishTarget::GitHubRelease]),
        "cargo/pkg-d publish-to = [\"github-release\"] must resolve to PublishTarget::GitHubRelease"
    );
}

/// An unknown `publish-to` value inside a `[[package]]` block must fail
/// `load()` with a `[[package]] publish-to: ...`-prefixed `UnknownKey`
/// error, not be silently dropped or panic.
#[test]
fn package_block_rejects_unknown_publish_to_value() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/my-crate\"\npublish-to = [\"bogus\"]\n",
    )
    .expect("write callisto.toml");

    let result = load(root);
    assert!(
        result.is_err(),
        "expected load() to reject unknown publish-to value in [[package]] block, got Ok"
    );
    let err = result.unwrap_err();
    assert!(
        matches!(&err, ConfigError::InvalidPublishTarget { location, .. } if location == "[[package]] publish-to"),
        "expected InvalidPublishTarget for '[[package]] publish-to', got: {err:?}"
    );
}

/// An unknown `release-trigger` value inside a `[[package]]` block must
/// fail `load()` rather than be silently dropped.
#[test]
fn package_block_rejects_unknown_release_trigger_value() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let root = tmp.path();
    fs::write(
        root.join("callisto.toml"),
        "[[package]]\nmatch = \"cargo/my-crate\"\nrelease-trigger = \"sometimes\"\n",
    )
    .expect("write callisto.toml");

    let result = load(root);
    assert!(
        result.is_err(),
        "expected load() to reject unknown release-trigger value in [[package]] block, got Ok"
    );
    assert!(
        matches!(result.unwrap_err(), ConfigError::InvalidReleaseTrigger { .. }),
        "expected InvalidReleaseTrigger error variant"
    );
}

const RELEASE_HEAD: &str = "[release]\nproduct-package = \"cargo/demo\"\n";
const ARTIFACT: &str =
    "\n[[release.artifact]]\npackage = \"cargo/demo\"\ntarget = \"aarch64-apple-darwin\"\nasset-name = \"demo.tar.gz\"\n";

const TARGET_LIST: &str =
    "targets = [\"x86_64-unknown-linux-gnu\", \"aarch64-apple-darwin\", \"x86_64-apple-darwin\"]\n";

fn product_release(body: &str) -> Result<ResolvedConfig, ConfigError> {
    let raw = toml::from_str::<RawConfig>(&format!("{RELEASE_HEAD}{body}")).expect("parse");
    resolve(Path::new("/workspace"), raw)
}

fn explicit_blocks() -> String {
    ["x86_64-unknown-linux-gnu", "aarch64-apple-darwin", "x86_64-apple-darwin"]
        .iter()
        .map(|target| {
            format!(
                "\n[[release.artifact]]\npackage = \"cargo/demo\"\ntarget = \"{target}\"\nasset-name = \"demo-{target}.tar.gz\"\n"
            )
        })
        .collect()
}

#[test]
fn targets_and_an_asset_name_template_resolve_to_the_explicit_artifacts() {
    let templated =
        product_release(&format!("{TARGET_LIST}asset-name = \"demo-{{target}}.tar.gz\"\n")).expect("templated");
    let explicit = product_release(&explicit_blocks()).expect("explicit");
    assert_eq!(templated.product_release, explicit.product_release);
}

#[test]
fn an_explicit_artifact_for_a_templated_target_is_an_error() {
    let body = format!(
        "{TARGET_LIST}asset-name = \"demo-{{target}}.tar.gz\"\n\n[[release.artifact]]\npackage = \"cargo/demo\"\ntarget = \"aarch64-apple-darwin\"\nasset-name = \"other.zip\"\n"
    );
    assert!(detail(product_release(&body)).contains("aarch64-apple-darwin"));
}

#[test]
fn an_explicit_artifact_for_a_target_the_template_omits_is_allowed() {
    let body = "targets = [\"x86_64-unknown-linux-gnu\"]\nasset-name = \"demo-{target}.tar.gz\"\n\n[[release.artifact]]\npackage = \"cargo/demo\"\ntarget = \"x86_64-pc-windows-msvc\"\nasset-name = \"demo-windows.zip\"\n";
    let config = product_release(body).expect("resolves");
    assert_eq!(config.product_release.expect("release").artifacts.len(), 2);
}

#[test]
fn only_the_target_placeholder_is_allowed_in_an_asset_name() {
    let body = format!("{TARGET_LIST}asset-name = \"demo-{{version}}-{{target}}.tar.gz\"\n");
    assert!(detail(product_release(&body)).contains("{target}"));
}

#[test]
fn targets_and_asset_name_come_together() {
    assert!(detail(product_release(TARGET_LIST)).contains("together"));
    assert!(detail(product_release("asset-name = \"demo-{target}.tar.gz\"\n")).contains("together"));
}

fn changelog_repository(config: &ResolvedConfig) -> Option<String> {
    config.changelog_repository.as_ref().map(GitHubRepository::as_slug)
}

fn detail(result: Result<ResolvedConfig, ConfigError>) -> String {
    match result {
        Err(ConfigError::InvalidProductRelease { detail }) => detail,
        other => panic!("expected InvalidProductRelease, got {:?}", other.map(|_| ())),
    }
}

#[test]
fn changelog_repository_resolves() {
    let config = bare_resolve("[changelog]\nrepository = \"orin-dx/callisto\"\n");
    assert_eq!(changelog_repository(&config).as_deref(), Some("orin-dx/callisto"));
    assert_eq!(changelog_repository(&bare_resolve("")), None);
}

/// The removed `[release.profiles]` and `[init]` tables are unknown keys now, not silently accepted.
#[test]
fn removed_legacy_tables_are_rejected() {
    for body in [
        "[release.profiles.production]\nproduct-package = \"cargo/legacy\"\n",
        "[init]\necosystems = [\"cargo\"]\n",
    ] {
        assert!(toml::from_str::<RawConfig>(body).is_err(), "{body}");
    }
}

#[test]
fn an_invalid_changelog_repository_is_rejected() {
    let raw = toml::from_str::<RawConfig>("[changelog]\nrepository = \"not a repo\"\n").expect("parse");
    match resolve(Path::new("/workspace"), raw) {
        Err(ConfigError::InvalidValue { message, .. }) => assert!(message.contains("not a repo"), "{message}"),
        other => panic!("expected InvalidValue, got {:?}", other.map(|_| ())),
    }
}

#[test]
fn load_is_read_parse_then_resolve() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let content = format!(
        "{RELEASE_HEAD}{ARTIFACT}\n[changelog]\nrepository = \"orin-dx/callisto\"\n\n[cascade]\nmode = \"always\"\n\n[registries.corp]\nkind = \"npm\"\nurl = \"https://corp.example/\"\n\n[[package]]\nmatch = \"cargo/demo\"\npublish-to = [\"crates-io\"]\n"
    );
    fs::write(tmp.path().join("callisto.toml"), &content).expect("write callisto.toml");
    let loaded = load(tmp.path()).unwrap();
    let resolved = resolve(tmp.path(), toml::from_str::<RawConfig>(&content).unwrap()).unwrap();
    assert_eq!(format!("{loaded:?}"), format!("{resolved:?}"));
    assert_eq!(loaded.cascade.mode, CascadeMode::Always);
    assert_eq!(changelog_repository(&loaded).as_deref(), Some("orin-dx/callisto"));
}

fn bare_resolve(body: &str) -> ResolvedConfig {
    let raw = toml::from_str::<RawConfig>(body).expect("parse");
    resolve(Path::new("/workspace"), raw).expect("resolve")
}

#[test]
fn changelog_layout_defaults_to_grouped_and_accepts_flat() {
    assert_eq!(bare_resolve("").changelog_layout, ChangelogLayout::Grouped);
    assert_eq!(bare_resolve("[changelog]\n").changelog_layout, ChangelogLayout::Grouped);
    assert_eq!(
        bare_resolve("[changelog]\nlayout = \"grouped\"\n").changelog_layout,
        ChangelogLayout::Grouped
    );
    assert_eq!(
        bare_resolve("[changelog]\nlayout = \"flat\"\n").changelog_layout,
        ChangelogLayout::Flat
    );
}

#[test]
fn an_unknown_changelog_layout_or_key_is_rejected() {
    let raw = toml::from_str::<RawConfig>("[changelog]\nlayout = \"fancy\"\n").expect("parse");
    let error = resolve(Path::new("/workspace"), raw).unwrap_err();
    assert!(
        matches!(&error, ConfigError::InvalidChangelogLayout { found, .. } if found == "fancy"),
        "{error}"
    );
    assert!(toml::from_str::<RawConfig>("[changelog]\ndate = true\n").is_err());
}

#[test]
fn fixed_group_provenance_is_explicit_when_configured() {
    let cfg = bare_resolve("[[fixed-group]]\nname = \"ab\"\nmembers = [\"cargo/pkg-a\", \"cargo/pkg-b\"]\n");
    assert_eq!(cfg.provenance(&ConfigKey::FIXED_GROUP), ConfigProvenance::Explicit);
}

#[test]
fn fixed_group_provenance_is_default_when_absent() {
    let cfg = bare_resolve("");
    assert_eq!(cfg.provenance(&ConfigKey::FIXED_GROUP), ConfigProvenance::Default);
}

#[test]
fn cascade_provenance_follows_whether_the_key_is_written_not_its_value() {
    for (key, field, values) in [
        (ConfigKey::CASCADE_MODE, "mode", ["always", "out-of-range"]),
        (ConfigKey::CASCADE_BUMP_SEVERITY, "bump-severity", ["minor", "patch"]),
    ] {
        assert_eq!(bare_resolve("[cascade]\n").provenance(&key), ConfigProvenance::Default);
        for value in values {
            let cfg = bare_resolve(&format!("[cascade]\n{field} = \"{value}\"\n"));
            assert_eq!(cfg.provenance(&key), ConfigProvenance::Explicit, "{key:?} = {value}");
        }
    }
}

#[test]
fn linked_group_provenance_is_explicit_when_configured() {
    let cfg = bare_resolve("[[linked-group]]\nname = \"ab\"\nmembers = [\"cargo/pkg-a\", \"cargo/pkg-b\"]\n");
    assert_eq!(cfg.provenance(&ConfigKey::LINKED_GROUP), ConfigProvenance::Explicit);
}

#[test]
fn linked_group_provenance_is_default_when_absent() {
    let cfg = bare_resolve("");
    assert_eq!(cfg.provenance(&ConfigKey::LINKED_GROUP), ConfigProvenance::Default);
}

#[test]
fn release_trigger_provenance_is_explicit_when_set_on_a_package_rule() {
    let cfg = bare_resolve("[[package]]\nmatch = \"cargo/demo\"\nrelease-trigger = \"auto\"\n");
    assert_eq!(cfg.provenance(&ConfigKey::RELEASE_TRIGGER), ConfigProvenance::Explicit);
}

#[test]
fn release_trigger_provenance_is_default_when_absent() {
    let cfg = bare_resolve("[[package]]\nmatch = \"cargo/demo\"\n");
    assert_eq!(cfg.provenance(&ConfigKey::RELEASE_TRIGGER), ConfigProvenance::Default);
}

#[test]
fn tag_template_provenance_is_explicit_when_set_on_a_package_rule() {
    let cfg = bare_resolve("[[package]]\nmatch = \"cargo/demo\"\ntag-template = \"v{version}\"\n");
    assert_eq!(cfg.provenance(&ConfigKey::TAG_TEMPLATE), ConfigProvenance::Explicit);
}

#[test]
fn tag_template_provenance_is_default_when_absent() {
    let cfg = bare_resolve("[[package]]\nmatch = \"cargo/demo\"\n");
    assert_eq!(cfg.provenance(&ConfigKey::TAG_TEMPLATE), ConfigProvenance::Default);
}

#[test]
fn pre_major_inference_provenance_is_explicit_when_set_on_a_package_rule() {
    let cfg = bare_resolve("[[package]]\nmatch = \"cargo/demo\"\npre-major-inference = \"conservative\"\n");
    assert_eq!(
        cfg.provenance(&ConfigKey::PRE_MAJOR_INFERENCE),
        ConfigProvenance::Explicit
    );
}

#[test]
fn pre_major_inference_provenance_is_default_when_absent() {
    let cfg = bare_resolve("[[package]]\nmatch = \"cargo/demo\"\n");
    assert_eq!(
        cfg.provenance(&ConfigKey::PRE_MAJOR_INFERENCE),
        ConfigProvenance::Default
    );
}

#[test]
fn a_match_with_any_glob_character_is_a_glob_and_any_other_is_exact() {
    for exact in ["cargo/a", "npm/@scope/pkg", "pypi/my_pkg.x"] {
        assert!(
            matches!(PackageMatch::parse(exact), Ok(PackageMatch::Exact(_))),
            "{exact}"
        );
    }
    for glob in [
        "cargo/a-*",
        "cargo/a?",
        "cargo/[ab]",
        "cargo/a]",
        "cargo/{a,b}",
        "npm/@scope/*",
    ] {
        assert!(matches!(PackageMatch::parse(glob), Ok(PackageMatch::Glob(_))), "{glob}");
    }
    // A glob character makes it a glob, so an unbalanced one is refused rather than read as an exact name.
    for malformed in ["cargo/[", "cargo/a}"] {
        assert!(PackageMatch::parse(malformed).is_err(), "{malformed}");
    }
}

/// Exact beats glob whatever the declaration order; among globs the first declared wins.
#[test]
fn the_exact_rule_wins_over_an_earlier_glob_and_the_first_glob_wins_among_globs() {
    let cfg = bare_resolve(
        "[[package]]\nmatch = \"cargo/*\"\npre-major-inference = \"conservative\"\n\n\
             [[package]]\nmatch = \"cargo/pkg-*\"\npre-major-inference = \"off\"\n\n\
             [[package]]\nmatch = \"cargo/pkg-a\"\npre-major-inference = \"conservative-feat\"\n",
    );
    let policy = |name: &str| {
        resolve_package_config(&[(Ecosystem::Cargo, name)], &cfg).and_then(|rule| rule.pre_major_inference)
    };
    assert_eq!(policy("pkg-a"), Some(PreMajorInferencePolicy::ConservativeFeat));
    assert_eq!(policy("pkg-b"), Some(PreMajorInferencePolicy::Conservative));
    assert_eq!(policy("other"), Some(PreMajorInferencePolicy::Conservative));
    assert_eq!(
        resolve_package_config(&[(Ecosystem::Npm, "pkg-a")], &cfg).map(|_| ()),
        None
    );
}

#[test]
fn exact_package_config_ignores_glob_rules() {
    let cfg = bare_resolve("[[package]]\nmatch = \"npm/*\"\npre-major-inference = \"conservative\"\n");
    let names = [(Ecosystem::Npm, "root")];
    assert!(exact_package_config(&names, &cfg).is_none());
    assert!(resolve_package_config(&names, &cfg).is_some());
}

#[test]
fn parse_raw_tolerates_leading_utf8_bom() {
    let raw = parse_raw(Path::new("callisto.toml"), "\u{FEFF}[changesets]\ndir = \".changes\"\n").unwrap();
    assert_eq!(raw.changesets.unwrap().dir.as_deref(), Some(".changes"));
}
