use super::*;

fn output(exit_code: i32, stdout: &str, stderr: &str) -> CommandOutput {
    CommandOutput {
        exit_code: Some(exit_code),
        stdout: stdout.to_string(),
        stderr: stderr.to_string(),
    }
}

fn failure_message(result: Result<PublishOutcome, RegistryError>) -> String {
    match result {
        Err(RegistryError::Other(message)) => message,
        other => panic!("expected an unclassified failure, got {other:?}"),
    }
}

/// pnpm prints its errors to stdout, so a failure with an empty stderr must still say why.
#[test]
fn a_failed_publish_reports_what_the_tool_printed_to_stdout() {
    let out = output(1, "ERR_PNPM_BAD_THING  something went wrong\nsecond line", "");
    for message in [
        failure_message(classify_npm_publish_output(&out)),
        failure_message(classify_cargo_output(&out)),
        failure_message(classify_uv_publish_output(&out)),
    ] {
        assert!(message.contains("ERR_PNPM_BAD_THING"), "{message}");
        assert!(message.contains("second line"), "{message}");
    }
}

fn v(raw: &str) -> Version {
    Version::parse(raw, callisto_model::VersionGrammar::SemVer).unwrap()
}

// ---------------------------------------------------------------- cargo

#[test]
fn cargo_publish_argv_uses_manifest_path_and_locked_with_no_registry_for_default() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("Cargo.toml");
    std::fs::write(&manifest, "[package]\nname = \"demo\"\nversion = \"1.0.0\"\n").unwrap();

    let argv = cargo_publish_argv(
        dir.path(),
        Path::new("."),
        "demo",
        &v("1.0.0"),
        None,
        CargoVerification::Build,
    )
    .unwrap();
    assert_eq!(argv.program, "cargo");
    assert!(argv.args.contains(&"--locked".to_string()));
    assert!(argv.args.contains(&"--manifest-path".to_string()));
    assert!(!argv.args.iter().any(|a| a == "--registry"));
    assert_eq!(argv.cwd, dir.path());
}

#[test]
fn a_cargo_publish_after_a_credential_free_package_skips_verification_and_a_local_one_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();
    let publish =
        |verification| cargo_publish_argv(dir.path(), Path::new("."), "demo", &v("1.0.0"), None, verification).unwrap();
    assert!(publish(CargoVerification::PackagedElsewhere)
        .args
        .contains(&"--no-verify".to_string()));
    assert!(!publish(CargoVerification::Build)
        .args
        .contains(&"--no-verify".to_string()));
}

#[test]
fn cargo_publish_runs_in_the_directory_of_the_workspace_that_governs_the_package() {
    let dir = tempfile::tempdir().unwrap();
    let write = |path: &str, text: &str| {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("native/Cargo.toml", "[workspace]\nmembers = [\"crates/*\"]\n");
    write(
        "native/crates/a/Cargo.toml",
        "[package]\nname = \"a\"\nversion = \"0.3.0\"\n",
    );

    let argv = cargo_publish_argv(
        dir.path(),
        Path::new("native/crates/a"),
        "a",
        &v("0.3.0"),
        None,
        CargoVerification::Build,
    )
    .unwrap();
    assert_eq!(argv.cwd, dir.path().join("native"));
    assert!(argv.args.contains(
        &dir.path()
            .join("native/crates/a/Cargo.toml")
            .to_string_lossy()
            .into_owned()
    ));
}

#[test]
fn cargo_publish_argv_adds_registry_flag_when_non_default() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"2.0.0\"\n",
    )
    .unwrap();

    let argv = cargo_publish_argv(
        dir.path(),
        Path::new("."),
        "demo",
        &v("2.0.0"),
        Some("my-registry"),
        CargoVerification::Build,
    )
    .unwrap();
    assert!(argv.args.windows(2).any(|w| w == ["--registry", "my-registry"]));
}

#[test]
fn cargo_publish_argv_rejects_ondisk_version_mismatch() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"1.0.0\"\n",
    )
    .unwrap();

    let err = cargo_publish_argv(
        dir.path(),
        Path::new("."),
        "demo",
        &v("2.0.0"),
        None,
        CargoVerification::Build,
    )
    .unwrap_err();
    assert!(
        matches!(err, GraphError::OnDiskVersionDrift { .. }),
        "expected OnDiskVersionDrift, got: {err:?}"
    );
}

#[test]
fn cargo_publish_argv_resolves_workspace_inherited_version() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/demo\"]\n\n[workspace.package]\nversion = \"3.1.4\"\n",
    )
    .unwrap();
    let crate_dir = dir.path().join("crates/demo");
    std::fs::create_dir_all(&crate_dir).unwrap();
    std::fs::write(
        crate_dir.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion.workspace = true\n",
    )
    .unwrap();

    let argv = cargo_publish_argv(
        dir.path(),
        Path::new("crates/demo"),
        "demo",
        &v("3.1.4"),
        None,
        CargoVerification::Build,
    )
    .unwrap();
    assert!(argv
        .args
        .iter()
        .any(|a| a.ends_with("crates/demo/Cargo.toml") || a.ends_with("crates\\demo\\Cargo.toml")));
}

// ------------------------------------------------------------------ npm

#[test]
fn detects_pnpm_from_lockfile() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("pnpm-lock.yaml"), "").unwrap();
    assert_eq!(detect_npm_package_manager(dir.path()).unwrap(), NpmPackageManager::Pnpm);
}

#[test]
fn detects_yarn_from_lockfile() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("yarn.lock"), "").unwrap();
    assert_eq!(detect_npm_package_manager(dir.path()).unwrap(), NpmPackageManager::Yarn);
}

#[test]
fn detects_bun_from_binary_lockfile() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("bun.lockb"), "").unwrap();
    assert_eq!(detect_npm_package_manager(dir.path()).unwrap(), NpmPackageManager::Bun);
}

#[test]
fn detects_bun_from_text_lockfile() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("bun.lock"), "").unwrap();
    assert_eq!(detect_npm_package_manager(dir.path()).unwrap(), NpmPackageManager::Bun);
}

#[test]
fn defaults_to_npm_with_no_recognized_lockfile() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(detect_npm_package_manager(dir.path()).unwrap(), NpmPackageManager::Npm);
}

/// Discovery reads a pnpm workspace from `pnpm-workspace.yaml`; so does publishing, lockfile or not.
#[test]
fn a_pnpm_workspace_file_without_a_lockfile_is_still_pnpm() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("pnpm-workspace.yaml"), "packages:\n  - 'packages/*'\n").unwrap();
    assert_eq!(detect_npm_package_manager(dir.path()).unwrap(), NpmPackageManager::Pnpm);
}

/// A directory that cannot be searched is an error, not a quiet fall back to `npm`.
#[cfg(unix)]
#[test]
fn an_uninspectable_workspace_is_an_error_not_npm() {
    let dir = tempfile::tempdir().unwrap();
    let locked = dir.path().join("locked");
    std::fs::create_dir(&locked).unwrap();
    let Some(guard) = callisto_fixtures::locked::Locked::unreadable(&locked) else {
        return;
    };
    let result = detect_npm_package_manager(&locked);
    drop(guard);
    assert!(result.is_err(), "{result:?}");
}

/// A package in a nested workspace packs with that workspace's tool.
#[test]
fn a_nested_workspace_packs_with_its_own_tool() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("web/packages/a")).unwrap();
    std::fs::write(
        dir.path().join("web/pnpm-workspace.yaml"),
        "packages:\n  - 'packages/*'\n",
    )
    .unwrap();
    let workspace = crate::workspace_owner::npm_workspace_dir(dir.path(), Path::new("web/packages/a")).unwrap();
    let manager = detect_npm_package_manager(&dir.path().join(&workspace)).unwrap();
    let package = dir.path().join("web/packages/a");
    let argv = npm_pack_argv(&package, manager, Path::new("/out"));
    assert_eq!(argv.program, "pnpm");
    assert_eq!(argv.cwd, package);
}

/// Each pack argv was checked against the real tool's help where it is installed (pnpm 11 and npm 11:
/// `--pack-destination`). Yarn berry's `--out` and bun's `pm pack --destination` come from their
/// documentation, not a local run.
#[test]
fn every_package_manager_packs_into_the_destination_with_its_own_flags() {
    let package = Path::new("/workspace/packages/a");
    let pack = |manager| npm_pack_argv(package, manager, Path::new("/out"));
    for (manager, program, args) in [
        (
            NpmPackageManager::Pnpm,
            "pnpm",
            vec!["pack", "--pack-destination", "/out"],
        ),
        (
            NpmPackageManager::Yarn,
            "yarn",
            vec!["pack", "--out", "/out/package.tgz"],
        ),
        (
            NpmPackageManager::Bun,
            "bun",
            vec!["pm", "pack", "--destination", "/out"],
        ),
        (
            NpmPackageManager::Npm,
            "npm",
            vec!["pack", "--pack-destination", "/out"],
        ),
    ] {
        let argv = pack(manager);
        assert_eq!(argv.program, program);
        assert_eq!(argv.args, args, "{program}");
        assert_eq!(argv.cwd, package, "{program} packs the directory it runs in");
    }
}

#[test]
fn the_npm_publish_argv_publishes_one_tarball_with_scripts_off() {
    let argv = npm_publish_tarball_argv(
        Path::new("/workspace"),
        Path::new("/handoff/s-cli-1.0.0.tgz"),
        "@s/cli",
        Some("next"),
        None,
        Some("https://registry.example.com"),
    );
    assert_eq!(argv.program, "npm");
    assert_eq!(argv.cwd, Path::new("/workspace"));
    assert_eq!(
        argv.args,
        vec![
            "publish",
            "/handoff/s-cli-1.0.0.tgz",
            "--ignore-scripts",
            "--tag",
            "next",
            "--access",
            "public",
            "--registry",
            "https://registry.example.com",
        ]
    );
    let tarball: Vec<&String> = argv.args.iter().filter(|arg| arg.ends_with(".tgz")).collect();
    assert_eq!(tarball.len(), 1, "a tarball path, never a directory: {:?}", argv.args);
}

/// A standalone package with no workspace is packed and published as a tarball by path: the publish names no
/// workspace, which native npm refuses for a root package ("No workspaces found"). Real npm, no network.
#[test]
fn a_standalone_root_package_packs_and_publishes_as_a_tarball_without_a_workspace_flag() {
    let package = tempfile::tempdir().unwrap();
    std::fs::write(
        package.path().join("package.json"),
        r#"{"name":"standalone-root","version":"1.0.0"}"#,
    )
    .unwrap();
    let out = tempfile::tempdir().unwrap();
    let pack = npm_pack_argv(package.path(), NpmPackageManager::Npm, out.path());
    let packed = std::process::Command::new(&pack.program)
        .args(&pack.args)
        .current_dir(&pack.cwd)
        .output()
        .expect("npm must be installed to run this test");
    assert!(packed.status.success(), "{}", String::from_utf8_lossy(&packed.stderr));
    let tarball = out.path().join("standalone-root-1.0.0.tgz");
    assert!(tarball.is_file());

    let mut publish = npm_publish_tarball_argv(package.path(), &tarball, "standalone-root", None, None, None);
    assert!(
        !publish.args.iter().any(|arg| arg.starts_with("--workspace")),
        "{:?}",
        publish.args
    );
    // `--dry-run` appears in the test only: it stops npm before it contacts a registry.
    publish.args.push("--dry-run".to_owned());
    let published = std::process::Command::new(&publish.program)
        .args(&publish.args)
        .current_dir(&publish.cwd)
        .output()
        .expect("npm must be installed to run this test");
    assert!(
        published.status.success(),
        "{}",
        String::from_utf8_lossy(&published.stderr)
    );
}

/// A workspace of `manager` (marked by its lockfile) with a package `pkg` and the extra files given.
fn workspace_with(lockfile: &str, files: &[(&str, &str)]) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("pkg")).unwrap();
    std::fs::write(
        dir.path().join("package.json"),
        r#"{"name":"root","private":true,"workspaces":["pkg"]}"#,
    )
    .unwrap();
    std::fs::write(dir.path().join(lockfile), "").unwrap();
    std::fs::write(
        dir.path().join("pkg/package.json"),
        r#"{"name":"pkg","version":"1.0.0"}"#,
    )
    .unwrap();
    for (name, text) in files {
        std::fs::write(dir.path().join(name), text).unwrap();
    }
    dir
}

fn refusal(dir: &tempfile::TempDir) -> Option<(&'static str, String)> {
    match require_registry_npm_publish_honors(dir.path(), Path::new("pkg")) {
        Ok(()) => None,
        Err(GraphError::UnsupportedRelease {
            feature: crate::error::UnsupportedReleaseFeature::NpmRegistryConfig { file, key },
        }) => Some((file, key)),
        Err(other) => panic!("{other:?}"),
    }
}

/// `npm publish <tarball>` ignores yarn's and bun's own registry settings, so a registry set only there is refused
/// before anything is published.
#[test]
fn a_registry_set_only_in_yarnrc_or_bunfig_is_refused_naming_the_file_and_key() {
    for (text, key) in [
        ("npmPublishRegistry: \"https://r.example/\"\n", "npmPublishRegistry"),
        ("npmRegistryServer: \"https://r.example/\"\n", "npmRegistryServer"),
        (
            "npmScopes:\n  acme:\n    npmPublishRegistry: \"https://r.example/\"\n",
            "npmScopes.acme.npmPublishRegistry",
        ),
        (
            "npmScopes:\n  acme:\n    npmRegistryServer: \"https://r.example/\"\n",
            "npmScopes.acme.npmRegistryServer",
        ),
    ] {
        let dir = workspace_with("yarn.lock", &[(".yarnrc.yml", text)]);
        assert_eq!(refusal(&dir), Some((".yarnrc.yml", key.to_owned())), "{text}");
    }
    for (text, key) in [
        ("[install]\nregistry = \"https://r.example/\"\n", "install.registry"),
        (
            "[install.scopes]\nacme = { url = \"https://r.example/\" }\n",
            "install.scopes.acme",
        ),
    ] {
        let dir = workspace_with("bun.lock", &[("bunfig.toml", text)]);
        assert_eq!(refusal(&dir), Some(("bunfig.toml", key.to_owned())), "{text}");
    }
}

/// A registry in `publishConfig.registry` or `.npmrc` is honored by `npm publish`, and settings that are not a
/// registry, or a file in a workspace that does not use that manager, are not refused.
#[test]
fn a_registry_npm_honors_or_no_registry_at_all_is_not_refused() {
    let publish_config = r#"{"name":"pkg","version":"1.0.0","publishConfig":{"registry":"https://r.example/"}}"#;
    let dir = workspace_with(
        "yarn.lock",
        &[(".yarnrc.yml", "nodeLinker: node-modules\nenableTelemetry: false\n")],
    );
    std::fs::write(dir.path().join("pkg/package.json"), publish_config).unwrap();
    std::fs::write(dir.path().join(".npmrc"), "registry=https://r.example/\n").unwrap();
    assert_eq!(refusal(&dir), None);

    let bun = workspace_with("bun.lock", &[("bunfig.toml", "[install]\nexact = true\n")]);
    assert_eq!(refusal(&bun), None);
    let no_file = workspace_with("yarn.lock", &[]);
    assert_eq!(refusal(&no_file), None);
    // Another manager's file is not read: npm publishes this workspace without consulting `.yarnrc.yml`.
    let npm = workspace_with("package-lock.json", &[(".yarnrc.yml", "npmPublishRegistry: x\n")]);
    assert_eq!(refusal(&npm), None);
}

#[test]
fn scoped_npm_package_without_explicit_access_publishes_public() {
    assert_eq!(npm_default_access("@s/cli", None), Some(NpmAccess::Public));
    assert_eq!(npm_default_access("cli", None), None);
    assert_eq!(
        npm_default_access("@s/cli", Some(NpmAccess::Restricted)),
        Some(NpmAccess::Restricted)
    );
    let publish = |name| npm_publish_tarball_argv(Path::new("/w"), Path::new("/t.tgz"), name, None, None, None);
    assert!(publish("@s/cli")
        .args
        .windows(2)
        .any(|pair| pair == ["--access", "public"]));
    assert!(!publish("cli").args.contains(&"--access".to_string()));
}

// ----------------------------------------------------------------- pypi

#[test]
fn pypi_build_argv_builds_both_distributions_into_the_given_directory() {
    let build = pypi_build_argv(Path::new("/tmp/src"), Path::new("/tmp/out"), 1_700_000_000).unwrap();
    assert_eq!(build.program, "env");
    assert_eq!(build.args[0], "SOURCE_DATE_EPOCH=1700000000");
    assert!(
        build.args[1] == "python3" || build.args[1] == "python",
        "{}",
        build.args[1]
    );
    assert_eq!(
        build.args[2..],
        ["-m", "build", "--sdist", "--wheel", "--outdir", "/tmp/out"]
    );
    assert_eq!(build.cwd, Path::new("/tmp/src"));
}

/// Only the named files are uploaded, with no glob and no `--check-url` for any target.
#[test]
fn pypi_upload_argv_names_each_file_and_never_skips_existing() {
    let files = [
        PathBuf::from("/tmp/out/my_pkg-1.2.3-py3-none-any.whl"),
        PathBuf::from("/tmp/out/my_pkg-1.2.3.tar.gz"),
    ];
    for index in [
        None,
        Some("https://upload.pypi.org/legacy/"),
        Some("http://127.0.0.1:4873/"),
    ] {
        let upload = pypi_upload_argv(Path::new("/workspace"), Path::new("packages/my-pkg"), index, &files);
        assert_eq!(upload.program, "uv");
        assert_eq!(upload.args[..2], ["publish", "--no-config"]);
        assert!(
            !upload.args.iter().any(|arg| arg.starts_with("--check-url")),
            "{:?}",
            upload.args
        );
        assert!(upload.args.iter().all(|arg| !arg.contains('*')), "{:?}", upload.args);
        assert_eq!(
            &upload.args[upload.args.len() - 2..],
            ["/tmp/out/my_pkg-1.2.3-py3-none-any.whl", "/tmp/out/my_pkg-1.2.3.tar.gz",]
        );
        assert_eq!(upload.cwd, Path::new("/workspace/packages/my-pkg"));
    }
}

#[test]
fn pypi_upload_argv_targets_a_private_index() {
    let upload = pypi_upload_argv(
        Path::new("/workspace"),
        Path::new("."),
        Some("https://pypi.example.com/legacy/"),
        &[PathBuf::from("/tmp/out/a.whl")],
    );
    assert_eq!(
        upload.args,
        vec![
            "publish",
            "--no-config",
            "--publish-url",
            "https://pypi.example.com/legacy/",
            "/tmp/out/a.whl"
        ]
    );
}

#[test]
fn resolve_python_interpreter_prefers_python3_over_python() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("python3"), "").unwrap();
    std::fs::write(dir.path().join("python"), "").unwrap();
    let path = std::env::join_paths([dir.path()]).unwrap();

    assert_eq!(resolve_python_interpreter(Some(&path)).unwrap(), "python3");
}

#[test]
fn resolve_python_interpreter_falls_back_to_python() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("python"), "").unwrap();
    let path = std::env::join_paths([dir.path()]).unwrap();

    assert_eq!(resolve_python_interpreter(Some(&path)).unwrap(), "python");
}

#[test]
fn resolve_python_interpreter_errors_naming_both_when_neither_found() {
    let dir = tempfile::tempdir().unwrap();
    let path = std::env::join_paths([dir.path()]).unwrap();

    let err = resolve_python_interpreter(Some(&path)).unwrap_err();
    let message = err.to_string();
    assert!(message.contains("python3"), "{message}");
    assert!(message.contains("python"), "{message}");
}

#[test]
fn resolve_python_interpreter_errors_when_path_is_unset() {
    let err = resolve_python_interpreter(None).unwrap_err();
    assert!(matches!(
        err,
        GraphError::ReleasePreconditionUnmet {
            requirement: ReleasePreconditionRequirement::PythonInterpreterOnPath
        }
    ));
}

// ---------------------------------------------------------- classification

#[test]
fn classify_cargo_output_recognizes_already_exists() {
    let out = output(101, "", "error: crate version `1.0.0` is already uploaded");
    assert!(matches!(
        classify_cargo_output(&out),
        Ok(PublishOutcome::AlreadyPublished)
    ));
}

#[test]
fn classify_cargo_output_success_is_published() {
    let out = output(0, "Uploading demo v1.0.0", "");
    assert!(matches!(classify_cargo_output(&out), Ok(PublishOutcome::Published)));
}

#[test]
fn classify_cargo_output_rate_limit_is_detected() {
    let out = output(1, "", "error: too many requests, retry after 30 seconds");
    match classify_cargo_output(&out) {
        Err(RegistryError::RateLimited(dur)) => assert_eq!(dur, Duration::from_secs(30)),
        other => panic!("expected RateLimited, got {other:?}"),
    }
}

#[test]
fn classify_cargo_output_ignores_bare_429_in_byte_counts() {
    let out = output(1, "", "429.1KiB compressed; some other failure");
    match classify_cargo_output(&out) {
        Err(RegistryError::Other(_)) => {}
        other => panic!("bare 429 byte count must not be classified as rate-limited, got {other:?}"),
    }
}

#[test]
fn classify_cargo_output_redacts_secrets_in_error_message() {
    temp_env::with_var("CARGO_REGISTRY_TOKEN", Some("super-secret-token-value"), || {
        let out = output(1, "", "authentication failed: token super-secret-token-value invalid");
        let err = classify_cargo_output(&out).unwrap_err();
        assert!(
            !err.to_string().contains("super-secret-token-value"),
            "secret must be redacted from error message, got: {err}"
        );
    });
}

#[test]
fn a_failed_publish_with_the_e409_code_is_already_published() {
    let out = output(1, "", "npm ERR! code E409\nnpm ERR! 409 Conflict");
    assert!(matches!(
        classify_npm_publish_output(&out),
        Ok(PublishOutcome::AlreadyPublished)
    ));
}

// A successful publish prints a shasum and bundle names; none of that is a conflict.
#[test]
fn a_successful_publish_is_published_whatever_it_prints() {
    let npm = output(
        0,
        "",
        "npm notice shasum: 3f2e409a1b2c3d4e5f60718293a4b5c6d7e8f901\nnpm notice chunk-e409.js\n+ pkg@1.0.0",
    );
    assert!(matches!(
        classify_npm_publish_output(&npm),
        Ok(PublishOutcome::Published)
    ));
    let cargo = output(
        0,
        "",
        "warning: file `notes.md` already exists in the package\nUploaded demo v1.0.0",
    );
    assert!(matches!(classify_cargo_output(&cargo), Ok(PublishOutcome::Published)));
}

#[test]
fn a_failed_publish_naming_a_bundle_called_e409_is_an_auth_failure() {
    let out = output(
        1,
        "",
        "npm error code E401\nnpm error 401 authentication required for chunk-e409.js",
    );
    assert!(matches!(
        classify_npm_publish_output(&out),
        Err(RegistryError::AuthFailed(_))
    ));
}

#[test]
fn a_failed_publish_with_the_epublishconflict_code_is_already_published() {
    let out = output(1, "", "npm error code EPUBLISHCONFLICT\nnpm error publish fail");
    assert!(matches!(
        classify_npm_publish_output(&out),
        Ok(PublishOutcome::AlreadyPublished)
    ));
}

#[test]
fn a_failed_publish_over_a_published_version_is_already_published() {
    let out = output(
        1,
        "",
        "npm error code E403\nnpm error 403 Forbidden - You cannot publish over the previously published versions: 1.0.0.",
    );
    assert!(matches!(
        classify_npm_publish_output(&out),
        Ok(PublishOutcome::AlreadyPublished)
    ));
}

#[test]
fn classify_npm_publish_output_auth_failure() {
    let out = output(1, "", "npm ERR! code E401\nnpm ERR! 401 authentication required");
    assert!(matches!(
        classify_npm_publish_output(&out),
        Err(RegistryError::AuthFailed(_))
    ));
}

// Captured from uv 0.12.19 `uv publish` against pypiserver 2.4.0 with htpasswd auth. uv prints only to stderr.

const UV_PUBLISHED: &str = "Publishing 2 files to http://127.0.0.1:18631/
Hashing capture_probe-0.1.0-py3-none-any.whl (1.1KiB)
Uploading capture_probe-0.1.0-py3-none-any.whl (1.1KiB)
Hashing capture_probe-0.1.0.tar.gz (798B)
Uploading capture_probe-0.1.0.tar.gz (798B)
";

const UV_FILE_EXISTS: &str = "Publishing 1 file to http://127.0.0.1:18631/
Hashing capture_probe-0.1.0-py3-none-any.whl (1.1KiB)
Uploading capture_probe-0.1.0-py3-none-any.whl (1.1KiB)
error: Failed to publish `dist/capture_probe-0.1.0-py3-none-any.whl` to `http://127.0.0.1:18631/`
  cause: Server returned status code 409 Conflict. Server says:
             <!DOCTYPE HTML PUBLIC \"-//IETF//DTD HTML 2.0//EN\">
             <html>
                 <head>
                     <title>Error: 409 Conflict</title>
                     <style type=\"text/css\">
                       html {background-color: #eee; font-family: sans;}
                       body {background-color: #fff; border: 1px solid #ddd;
                             padding: 15px; margin: 15px;}
                       pre {background-color: #eee; border: 1px solid #ddd; padding: 5px;}
                     </style>
                 </head>
                 <body>
                     <h1>Error: 409 Conflict</h1>
                     <p>Sorry, the requested URL <tt>&#039;http://127.0.0.1:18631/&#039;</tt>
                        caused an error:</p>
                     <pre>Package &#039;capture_probe-0.1.0-py3-none-any.whl&#039; already exists!
           You may start server with `--overwrite` option.</pre>
                 </body>
             </html>
";

const UV_AUTH_REFUSED: &str = "Publishing 1 file to http://127.0.0.1:18631/
Hashing capture_probe-0.1.0-py3-none-any.whl (1.2KiB)
Uploading capture_probe-0.1.0-py3-none-any.whl (1.2KiB)
error: Failed to publish `dist2/capture_probe-0.1.0-py3-none-any.whl` to `http://127.0.0.1:18631/`
  cause: Server returned status code 403 Forbidden. Server says:
             <!DOCTYPE HTML PUBLIC \"-//IETF//DTD HTML 2.0//EN\">
             <html>
                 <head>
                     <title>Error: 403 Forbidden</title>
                     <style type=\"text/css\">
                       html {background-color: #eee; font-family: sans;}
                       body {background-color: #fff; border: 1px solid #ddd;
                             padding: 15px; margin: 15px;}
                       pre {background-color: #eee; border: 1px solid #ddd; padding: 5px;}
                     </style>
                 </head>
                 <body>
                     <h1>Error: 403 Forbidden</h1>
                     <p>Sorry, the requested URL <tt>&#039;http://127.0.0.1:18631/&#039;</tt>
                        caused an error:</p>
                     <pre>None</pre>
                 </body>
             </html>
";

const UV_NO_CREDENTIALS: &str = "Publishing 1 file to http://127.0.0.1:18631/
Hashing capture_probe-0.1.0-py3-none-any.whl (1.2KiB)
Uploading capture_probe-0.1.0-py3-none-any.whl (1.2KiB)
error: Failed to publish `dist2/capture_probe-0.1.0-py3-none-any.whl` to `http://127.0.0.1:18631/`
  cause: Failed to send POST request
  cause: Missing credentials for http://127.0.0.1:18631/
";

const UV_SERVER_DOWN: &str = "Publishing 1 file to http://127.0.0.1:18631/
Hashing capture_probe-0.1.0-py3-none-any.whl (1.2KiB)
Uploading capture_probe-0.1.0-py3-none-any.whl (1.2KiB)
error: Failed to publish `dist2/capture_probe-0.1.0-py3-none-any.whl` to `http://127.0.0.1:18631/`
  cause: Failed to send POST request
  cause: error sending request for url (http://127.0.0.1:18631/)
  cause: client error (Connect)
  cause: tcp connect error
  cause: Connection refused (os error 61)
";

#[test]
fn classify_uv_publish_output_success_is_published() {
    assert!(matches!(
        classify_uv_publish_output(&output(0, "", UV_PUBLISHED)),
        Ok(PublishOutcome::Published)
    ));
}

/// A file already on the index fails the run, whatever its bytes: never a skip or an adoption.
#[test]
fn classify_uv_publish_output_existing_file_fails_closed() {
    let Err(RegistryError::Other(message)) = classify_uv_publish_output(&output(2, "", UV_FILE_EXISTS)) else {
        panic!("a conflicting upload is an unclassified failure");
    };
    assert!(message.contains("409 Conflict"), "{message}");
}

#[test]
fn classify_uv_publish_output_refused_or_missing_credentials_is_an_auth_failure() {
    for stderr in [UV_AUTH_REFUSED, UV_NO_CREDENTIALS] {
        assert!(
            matches!(
                classify_uv_publish_output(&output(2, "", stderr)),
                Err(RegistryError::AuthFailed(_))
            ),
            "{stderr}"
        );
    }
}

#[test]
fn classify_uv_publish_output_unreachable_server_is_other() {
    let Err(RegistryError::Other(message)) = classify_uv_publish_output(&output(2, "", UV_SERVER_DOWN)) else {
        panic!("an unreachable server is an unclassified failure");
    };
    assert!(message.contains("Connection refused"), "{message}");
}

#[test]
fn utf8_bom_is_tolerated_in_cargo_toml_yarnrc_and_bunfig() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "\u{FEFF}[package]\nname = \"demo\"\nversion = \"1.2.3\"\n",
    )
    .unwrap();
    let argv = cargo_publish_argv(
        root,
        Path::new("."),
        "demo",
        &Version::semver(1, 2, 3),
        None,
        CargoVerification::Build,
    )
    .unwrap();
    assert_eq!(argv.program, "cargo");

    let yarn_dir = tempfile::tempdir().unwrap();
    std::fs::write(yarn_dir.path().join("yarn.lock"), "").unwrap();
    std::fs::write(
        yarn_dir.path().join(".yarnrc.yml"),
        "\u{FEFF}npmPublishRegistry: https://npm.example/\n",
    )
    .unwrap();
    let err = require_registry_npm_publish_honors(yarn_dir.path(), Path::new(".")).unwrap_err();
    assert!(
        matches!(
            err,
            GraphError::UnsupportedRelease {
                feature: crate::error::UnsupportedReleaseFeature::NpmRegistryConfig {
                    file: ".yarnrc.yml",
                    ..
                }
            }
        ),
        "{err:?}"
    );

    let bun_dir = tempfile::tempdir().unwrap();
    std::fs::write(bun_dir.path().join("bun.lock"), "").unwrap();
    std::fs::write(
        bun_dir.path().join("bunfig.toml"),
        "\u{FEFF}[install]\nregistry = \"https://npm.example/\"\n",
    )
    .unwrap();
    let err = require_registry_npm_publish_honors(bun_dir.path(), Path::new(".")).unwrap_err();
    assert!(
        matches!(
            err,
            GraphError::UnsupportedRelease {
                feature: crate::error::UnsupportedReleaseFeature::NpmRegistryConfig {
                    file: "bunfig.toml",
                    ..
                }
            }
        ),
        "{err:?}"
    );
}
