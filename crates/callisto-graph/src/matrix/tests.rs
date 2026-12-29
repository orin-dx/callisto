use super::*;
use callisto_model::PackageId;

fn pkg_id(name: &str) -> PackageId {
    PackageId::bare(name).unwrap()
}

fn input(name: &str, dir: &std::path::Path) -> MatrixPackageInput {
    MatrixPackageInput {
        id: pkg_id(name),
        dir_abs: dir.to_path_buf(),
        dir_rel: name.to_string(),
        name: name.to_string(),
    }
}

fn napi_crate(lib_name: &str, manifest_path: &str) -> NapiCrate {
    NapiCrate {
        lib_name: lib_name.to_owned(),
        manifest_path: manifest_path.to_owned(),
    }
}

fn napi_path(crates: &[NapiCrate], package_json: &str) -> Result<Option<String>, GraphError> {
    let pkg = input("packages/napi", Path::new("."));
    napi_manifest_path(&pkg, &serde_json::from_str(package_json).unwrap(), crates)
}

#[test]
fn napi_crate_in_the_package_dir_needs_no_manifest_path() {
    let json = r#"{"napi":{"binaryName":"addon"}}"#;
    for lib in ["addon", "other_name"] {
        let crates = [
            napi_crate(lib, "packages/napi/Cargo.toml"),
            napi_crate("addon", "crates/addon/Cargo.toml"),
        ];
        assert_eq!(napi_path(&crates, json).unwrap(), None);
    }
}

#[test]
fn split_napi_crate_is_matched_by_binary_name() {
    let crates = [
        napi_crate("oxc_react_docgen_napi", "crates/binding/Cargo.toml"),
        napi_crate("other", "crates/other/Cargo.toml"),
    ];
    let json = r#"{"napi":{"binaryName":"oxc_react_docgen_napi"}}"#;
    assert_eq!(
        napi_path(&crates, json).unwrap().as_deref(),
        Some("crates/binding/Cargo.toml")
    );
    let default = [napi_crate("index", "crates/index/Cargo.toml")];
    assert_eq!(
        napi_path(&default, r#"{"napi":{}}"#).unwrap().as_deref(),
        Some("crates/index/Cargo.toml")
    );
}

#[test]
fn zero_or_several_napi_crates_error_listing_candidates() {
    let json = r#"{"napi":{"binaryName":"addon"}}"#;
    let zero = napi_path(&[napi_crate("other", "crates/other/Cargo.toml")], json).unwrap_err();
    assert!(
        matches!(&zero, GraphError::NapiCrateUnresolved { candidates, .. } if candidates == &["crates/other/Cargo.toml (lib `other`)"]),
        "{zero}"
    );
    let crates = [
        napi_crate("addon", "crates/a/Cargo.toml"),
        napi_crate("addon", "crates/b/Cargo.toml"),
        napi_crate("other", "crates/other/Cargo.toml"),
    ];
    let several = napi_path(&crates, json).unwrap_err();
    assert!(
        matches!(&several, GraphError::NapiCrateUnresolved { candidates, .. } if candidates.len() == 2),
        "{several}"
    );
    assert!(several.to_string().contains("crates/a/Cargo.toml"), "{several}");
}

/// No packages declare anything -> the empty-report shape.
#[test]
fn build_matrix_report_empty_workspace_produces_empty_report() {
    let report = build_matrix_report(&[], None).unwrap();
    assert_eq!(report.schema_version, callisto_model::PACKAGE_REPORT_SCHEMA_VERSION);
    assert!(report.platform_targets.is_empty());
    assert!(report.runtime_versions.is_empty());
    assert!(report.diagnostics.is_empty());
}

/// PlatformTargets and runtimeVersions keys are ordered
/// lexicographically by package name across 3+ packages.
#[test]
fn build_matrix_report_orders_packages_lexicographically() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["zeta", "alpha", "mid"] {
        let dir = tmp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            r#"{"napi":{"targets":["aarch64-apple-darwin"]}}"#,
        )
        .unwrap();
    }
    let inputs = vec![
        input("zeta", &tmp.path().join("zeta")),
        input("alpha", &tmp.path().join("alpha")),
        input("mid", &tmp.path().join("mid")),
    ];
    let report = build_matrix_report(&inputs, None).unwrap();
    let keys: Vec<&String> = report.platform_targets.keys().collect();
    assert_eq!(keys, vec!["alpha", "mid", "zeta"]);
}

/// Two distinct packages declaring the same triple must produce
/// distinct artifactName values, each embedding that package's own name.
#[test]
fn build_matrix_report_same_triple_two_packages_have_distinct_artifact_names() {
    let tmp = tempfile::tempdir().unwrap();
    for name in ["pkg-a", "pkg-b"] {
        let dir = tmp.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            r#"{"napi":{"targets":["aarch64-apple-darwin"]}}"#,
        )
        .unwrap();
    }
    let inputs = vec![
        input("pkg-a", &tmp.path().join("pkg-a")),
        input("pkg-b", &tmp.path().join("pkg-b")),
    ];
    let report = build_matrix_report(&inputs, None).unwrap();

    let artifact_name = |pkg: &str| report.platform_targets[pkg].targets[0].artifact_name.clone();
    let a = artifact_name("pkg-a");
    let b = artifact_name("pkg-b");
    assert_eq!(a, "pkg-a-darwin-arm64");
    assert_eq!(b, "pkg-b-darwin-arm64");
    assert_ne!(a, b);
}

/// A package with both engines.node and requires-python gets a
/// two-element runtimeVersions array, npm before python, and this is not
/// an error.
#[test]
fn build_matrix_report_dual_manifest_runtime_versions_npm_before_python() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("dual-pkg");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("package.json"), r#"{"engines":{"node":">=20.0.0"}}"#).unwrap();
    std::fs::write(dir.join("pyproject.toml"), "[project]\nrequires-python = \">=3.9\"\n").unwrap();

    let report = build_matrix_report(&[input("dual-pkg", &dir)], None).unwrap();
    let entries = report
        .runtime_versions
        .get("dual-pkg")
        .expect("dual-pkg must have runtimeVersions entries");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].ecosystem, RuntimeEcosystem::Npm);
    assert_eq!(entries[0].range, ">=20.0.0");
    assert_eq!(entries[1].ecosystem, RuntimeEcosystem::Python);
    assert_eq!(entries[1].range, ">=3.9");
}

/// `package.json` is parsed at most once per package and shared by the platformTargets and runtimeVersions
/// paths, so one declaring both `napi.targets` and `engines.node` populates both report sections.
#[test]
fn build_matrix_report_single_file_serves_both_platform_and_runtime_extraction() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("dual-field-pkg");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("package.json"),
        r#"{"napi":{"targets":["aarch64-apple-darwin"]},"engines":{"node":">=20.0.0"}}"#,
    )
    .unwrap();

    let report = build_matrix_report(&[input("dual-field-pkg", &dir)], None).unwrap();

    let group = report
        .platform_targets
        .get("dual-field-pkg")
        .expect("dual-field-pkg must have a platformTargets entry");
    assert_eq!(group.targets.len(), 1);
    assert_eq!(group.targets[0].triple, "aarch64-apple-darwin");

    let entries = report
        .runtime_versions
        .get("dual-field-pkg")
        .expect("dual-field-pkg must have a runtimeVersions entry");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].ecosystem, RuntimeEcosystem::Npm);
    assert_eq!(entries[0].range, ">=20.0.0");
}

/// A package.json with napi.targets AND a pyproject.toml with
/// [tool.maturin].targets in the same directory is a hard error.
#[test]
fn select_platform_target_source_conflicting_sources_errors() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("package.json"),
        r#"{"napi":{"targets":["aarch64-apple-darwin"]}}"#,
    )
    .unwrap();
    std::fs::write(
        tmp.path().join("pyproject.toml"),
        "[tool.maturin]\ntargets = [\"x86_64-unknown-linux-gnu\"]\n",
    )
    .unwrap();
    let pkg_json_val = parse_package_json(&tmp.path().join("package.json")).unwrap();
    let pyproject_val = parse_pyproject_toml(&tmp.path().join("pyproject.toml")).unwrap();

    let err = select_platform_target_source(
        tmp.path(),
        &pkg_id("native-mod"),
        pkg_json_val.as_ref(),
        pyproject_val.as_ref(),
    )
    .unwrap_err();
    match err {
        GraphError::ConflictingPlatformTargetSources {
            package,
            napi_source,
            maturin_source,
        } => {
            assert_eq!(package, pkg_id("native-mod"));
            assert_eq!(napi_source, "napi.targets");
            assert_eq!(maturin_source, "[tool.maturin].targets");
        }
        other => panic!("expected ConflictingPlatformTargetSources, got {other:?}"),
    }
}

/// Neither manifest declares platform
/// targets -> None.
#[test]
fn select_platform_target_source_no_manifests_returns_none() {
    let tmp = tempfile::tempdir().unwrap();
    let result = select_platform_target_source(tmp.path(), &pkg_id("plain-pkg"), None, None).unwrap();
    assert!(result.is_none());
}

/// An explicitly empty napi.targets = [] must be distinguishable
/// from the field being absent entirely.
#[test]
fn read_napi_targets_distinguishes_absent_from_present_empty() {
    let tmp = tempfile::tempdir().unwrap();
    let absent_path = tmp.path().join("absent.json");
    std::fs::write(&absent_path, r#"{"name":"pkg"}"#).unwrap();
    let absent_val = parse_package_json(&absent_path).unwrap().unwrap();
    assert_eq!(
        read_napi_targets(&absent_path, &absent_val).unwrap(),
        NapiTargetsField::Absent
    );

    let empty_path = tmp.path().join("empty.json");
    std::fs::write(&empty_path, r#"{"napi":{"targets":[]}}"#).unwrap();
    let empty_val = parse_package_json(&empty_path).unwrap().unwrap();
    assert_eq!(
        read_napi_targets(&empty_path, &empty_val).unwrap(),
        NapiTargetsField::Present(vec![])
    );

    let populated_path = tmp.path().join("populated.json");
    std::fs::write(
        &populated_path,
        r#"{"napi":{"targets":["aarch64-apple-darwin","x86_64-unknown-linux-gnu"]}}"#,
    )
    .unwrap();
    let populated_val = parse_package_json(&populated_path).unwrap().unwrap();
    assert_eq!(
        read_napi_targets(&populated_path, &populated_val).unwrap(),
        NapiTargetsField::Present(vec![
            "aarch64-apple-darwin".to_string(),
            "x86_64-unknown-linux-gnu".to_string()
        ])
    );
}

/// Malformed JSON syntax must be a hard read error naming the
/// path. Now surfaced by `parse_package_json` (the shared read+parse
/// step), rather than by `read_napi_targets` itself, since parsing is no
/// longer that function's job.
#[test]
fn parse_package_json_malformed_json_is_error() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bad.json");
    std::fs::write(&path, r#"{"napi":{"targets":["a",]}}"#).unwrap(); // trailing comma
    let err = parse_package_json(&path).unwrap_err();
    assert!(
        format!("{err}").contains(&path.display().to_string()),
        "error must name the malformed path: {err}"
    );
}

/// Napi.targets present but not a JSON array (a bare string) must
/// be a hard error, not silently treated as absent.
#[test]
fn read_napi_targets_non_array_value_is_error() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("wrong_type.json");
    std::fs::write(&path, r#"{"napi":{"targets":"aarch64-apple-darwin"}}"#).unwrap();
    let val = parse_package_json(&path).unwrap().unwrap();
    let err = read_napi_targets(&path, &val).unwrap_err();
    assert!(
        format!("{err}").contains(&path.display().to_string()),
        "error must name the malformed path: {err}"
    );
}

/// Table-driven assertion of all 18 (hostRunner, useCross) pairs.
#[test]
fn triple_host_runner_use_cross_matches_all_18_triples() {
    let expected: &[(&str, &str, bool)] = &[
        ("aarch64-apple-darwin", "macos-15-intel", false),
        ("x86_64-apple-darwin", "macos-15-intel", false),
        ("x86_64-unknown-linux-gnu", "ubuntu-latest", false),
        ("x86_64-unknown-linux-musl", "ubuntu-latest", true),
        ("aarch64-unknown-linux-gnu", "ubuntu-latest", true),
        ("aarch64-unknown-linux-musl", "ubuntu-latest", true),
        ("x86_64-pc-windows-msvc", "windows-latest", false),
        ("i686-pc-windows-msvc", "windows-latest", false),
        ("aarch64-pc-windows-msvc", "windows-latest", false),
        ("armv7-unknown-linux-gnueabihf", "ubuntu-latest", true),
        ("x86_64-unknown-freebsd", "ubuntu-latest", true),
        ("aarch64-linux-android", "ubuntu-latest", true),
        ("armv7-linux-androideabi", "ubuntu-latest", true),
        ("riscv64gc-unknown-linux-gnu", "ubuntu-latest", true),
        ("powerpc64le-unknown-linux-gnu", "ubuntu-latest", true),
        ("s390x-unknown-linux-gnu", "ubuntu-latest", true),
        ("wasm32-wasip1", "ubuntu-latest", false),
        ("wasm32-unknown-unknown", "ubuntu-latest", false),
    ];
    assert_eq!(expected.len(), 18, "sanity check: table must cover exactly 18 triples");
    for &(triple, host_runner, use_cross) in expected {
        let (got_runner, got_cross) = triple_host_runner_use_cross(triple)
            .unwrap_or_else(|| panic!("triple_host_runner_use_cross returned None for known triple `{triple}`"));
        assert_eq!(got_runner, host_runner, "hostRunner mismatch for `{triple}`");
        assert_eq!(got_cross, use_cross, "useCross mismatch for `{triple}`");
    }
}

/// ArtifactName combines the already-workspace-unique
/// package_name with platform/arch[/abi], matching napi-rs's own
/// published-package and recommended-CI-artifact convention.
#[test]
fn artifact_name_for_package_platform_embeds_package_name_and_platform_arch_abi() {
    assert_eq!(
        artifact_name_for_package_platform("native-mod", "darwin", "arm64", None),
        "native-mod-darwin-arm64"
    );
    assert_eq!(
        artifact_name_for_package_platform("other-pkg", "linux", "x64", Some("musl")),
        "other-pkg-linux-x64-musl"
    );
}

/// `/` is one of `actions/upload-artifact`'s forbidden artifact-name
/// characters. An npm scoped package name (e.g. `@scope/addon`) must not
/// leak a raw `/` into artifactName, or every `gh run download`/
/// `actions/upload-artifact` call for that package fails outright.
#[test]
fn artifact_name_for_package_platform_sanitizes_scoped_npm_package_name() {
    let name = artifact_name_for_package_platform("@scope/addon", "darwin", "arm64", None);
    assert!(!name.contains('/'), "artifactName must not contain '/': {name}");
    assert_eq!(name, "@scope-addon-darwin-arm64");
}

/// An unrecognised triple must return None, not panic or fall back to a
/// default -- callers use this to drive the unrecognised-triple diagnostic path.
#[test]
fn triple_host_runner_use_cross_unknown_triple_returns_none() {
    assert!(triple_host_runner_use_cross("sparc64-unknown-linux-gnu").is_none());
}

/// Mapping slice, with abi null on non-linux platforms:
/// build_platform_target must combine triple_to_role's platform/arch/abi
/// with the CI table's hostRunner/useCross/artifactName.
#[test]
fn build_platform_target_combines_role_and_ci_table() {
    let t = build_platform_target("aarch64-apple-darwin", "packages/native-mod", "native-mod")
        .expect("aarch64-apple-darwin must be recognised");
    assert_eq!(t.triple, "aarch64-apple-darwin");
    assert_eq!(t.platform, "darwin");
    assert_eq!(t.arch, "arm64");
    assert_eq!(t.abi, None, "darwin targets must serialize abi as null");
    assert_eq!(t.host_runner, "macos-15-intel");
    assert!(!t.use_cross);
    assert_eq!(t.artifact_name, "native-mod-darwin-arm64");
    assert_eq!(t.package_dir, "packages/native-mod");
    assert_eq!(t.package_name, "native-mod");
}

/// A linux triple must carry a non-null abi string.
#[test]
fn build_platform_target_linux_triple_has_non_null_abi() {
    let t = build_platform_target("x86_64-unknown-linux-gnu", "pkg-dir", "pkg-name")
        .expect("x86_64-unknown-linux-gnu must be recognised");
    assert_eq!(t.abi, Some("gnu".to_string()));
}

/// An unrecognised triple must return None -- this is the hook the unrecognised-triple
/// diagnostic path (added in a later task) relies on.
#[test]
fn build_platform_target_unrecognised_triple_returns_none() {
    assert!(build_platform_target("sparc64-unknown-linux-gnu", "dir", "name").is_none());
}

/// One triple per remaining platform family (win32, freebsd,
/// android, wasi, and unknown/wasm32-unknown-unknown) must all carry a
/// null abi -- extending the darwin/linux coverage above to the rest of
/// the recognised triples' platform families.
#[test]
fn build_platform_target_null_abi_families_table_driven() {
    let cases: &[(&str, &str)] = &[
        ("x86_64-pc-windows-msvc", "win32"),
        ("x86_64-unknown-freebsd", "freebsd"),
        ("aarch64-linux-android", "android"),
        ("wasm32-wasip1", "wasi"),
        ("wasm32-unknown-unknown", "unknown"),
    ];
    for &(triple, expected_platform) in cases {
        let t = build_platform_target(triple, "dir", "name").unwrap_or_else(|| panic!("{triple} must be recognised"));
        assert_eq!(t.platform, expected_platform, "platform mismatch for `{triple}`");
        assert_eq!(t.abi, None, "abi must be null for `{triple}`");
    }
}

/// [tool.maturin].targets reads as a plain Vec<String>
/// when present, None when absent.
#[test]
fn read_maturin_targets_reads_present_and_absent() {
    let tmp = tempfile::tempdir().unwrap();
    let absent_path = tmp.path().join("absent.toml");
    std::fs::write(&absent_path, "[project]\nname = \"pkg\"\n").unwrap();
    let absent_val = parse_pyproject_toml(&absent_path).unwrap().unwrap();
    assert_eq!(read_maturin_targets(&absent_path, &absent_val).unwrap(), None);

    let present_path = tmp.path().join("present.toml");
    std::fs::write(
        &present_path,
        "[tool.maturin]\ntargets = [\"x86_64-unknown-linux-gnu\", \"aarch64-apple-darwin\"]\n",
    )
    .unwrap();
    let present_val = parse_pyproject_toml(&present_path).unwrap().unwrap();
    assert_eq!(
        read_maturin_targets(&present_path, &present_val).unwrap(),
        Some(vec![
            "x86_64-unknown-linux-gnu".to_string(),
            "aarch64-apple-darwin".to_string()
        ])
    );
}

/// [tool.maturin].targets = [] (present, explicitly empty) must be
/// distinguishable from absent -- Some(vec![]), not None.
#[test]
fn read_maturin_targets_present_empty_is_some_empty_vec() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("empty.toml");
    std::fs::write(&path, "[tool.maturin]\ntargets = []\n").unwrap();
    let val = parse_pyproject_toml(&path).unwrap().unwrap();
    assert_eq!(read_maturin_targets(&path, &val).unwrap(), Some(vec![]));
}

/// Malformed TOML syntax must be a hard error naming the path.
/// Now surfaced by `parse_pyproject_toml` (the shared read+parse step),
/// rather than by `read_maturin_targets` itself, since parsing is no
/// longer that function's job.
#[test]
fn parse_pyproject_toml_malformed_toml_is_error() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bad.toml");
    std::fs::write(&path, "[tool.maturin]\ntargets = [\"unterminated\n").unwrap();
    let err = parse_pyproject_toml(&path).unwrap_err();
    assert!(
        format!("{err}").contains(&path.display().to_string()),
        "error must name the malformed path: {err}"
    );
}

/// [tool.maturin].targets present but not an array must be a
/// hard error.
#[test]
fn read_maturin_targets_non_array_value_is_error() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("wrong_type.toml");
    std::fs::write(&path, "[tool.maturin]\ntargets = \"x86_64-unknown-linux-gnu\"\n").unwrap();
    let val = parse_pyproject_toml(&path).unwrap().unwrap();
    let err = read_maturin_targets(&path, &val).unwrap_err();
    assert!(
        format!("{err}").contains(&path.display().to_string()),
        "error must name the malformed path: {err}"
    );
}

/// Engines.node reads as a raw string; absent is None.
#[test]
fn read_engines_node_reads_present_and_absent() {
    let tmp = tempfile::tempdir().unwrap();
    let present = tmp.path().join("present.json");
    std::fs::write(&present, r#"{"engines":{"node":">=20.0.0"}}"#).unwrap();
    let present_val = parse_package_json(&present).unwrap().unwrap();
    assert_eq!(
        read_engines_node(&present, &present_val).unwrap(),
        Some(">=20.0.0".to_string())
    );

    let absent = tmp.path().join("absent.json");
    std::fs::write(&absent, r#"{"name":"pkg"}"#).unwrap();
    let absent_val = parse_package_json(&absent).unwrap().unwrap();
    assert_eq!(read_engines_node(&absent, &absent_val).unwrap(), None);
}

/// Engines.node present but not a string (e.g. a number) is a
/// hard error.
#[test]
fn read_engines_node_non_string_value_is_error() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("wrong_type.json");
    std::fs::write(&path, r#"{"engines":{"node":20}}"#).unwrap();
    let val = parse_package_json(&path).unwrap().unwrap();
    assert!(read_engines_node(&path, &val).is_err());
}

/// Requires-python reads as a raw string; absent is None.
#[test]
fn read_requires_python_reads_present_and_absent() {
    let tmp = tempfile::tempdir().unwrap();
    let present = tmp.path().join("present.toml");
    std::fs::write(&present, "[project]\nrequires-python = \">=3.9\"\n").unwrap();
    let present_val = parse_pyproject_toml(&present).unwrap().unwrap();
    assert_eq!(
        read_requires_python(&present, &present_val).unwrap(),
        Some(">=3.9".to_string())
    );

    let absent = tmp.path().join("absent.toml");
    std::fs::write(&absent, "[project]\nname = \"pkg\"\n").unwrap();
    let absent_val = parse_pyproject_toml(&absent).unwrap().unwrap();
    assert_eq!(read_requires_python(&absent, &absent_val).unwrap(), None);
}

/// Requires-python present but not a string is a hard error.
#[test]
fn read_requires_python_non_string_value_is_error() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("wrong_type.toml");
    std::fs::write(&path, "[project]\nrequires-python = 39\n").unwrap();
    let val = parse_pyproject_toml(&path).unwrap().unwrap();
    assert!(read_requires_python(&path, &val).is_err());
}

/// An unrecognised triple is excluded from targets[] and reported
/// as a warning diagnostic naming the triple and the package; recognised
/// triples in the same declaration remain present.
#[test]
fn assemble_platform_target_group_unrecognised_triple_produces_diagnostic() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("package.json"),
        r#"{"napi":{"targets":["sparc64-unknown-linux-gnu","aarch64-apple-darwin"]}}"#,
    )
    .unwrap();

    let pkg_json_val = parse_package_json(&tmp.path().join("package.json")).unwrap();
    let pyproject_val = parse_pyproject_toml(&tmp.path().join("pyproject.toml")).unwrap();

    let (group, diagnostics) = assemble_platform_target_group(
        tmp.path(),
        "native-mod",
        "native-mod",
        &pkg_id("native-mod"),
        pkg_json_val.as_ref(),
        pyproject_val.as_ref(),
    )
    .unwrap();
    let group = group.expect("group must be present");
    assert_eq!(group.targets.len(), 1, "only the recognised triple must remain");
    assert_eq!(group.targets[0].triple, "aarch64-apple-darwin");

    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, DiagnosticCode::UnrecognisedPlatformTriple);
    assert!(diagnostics[0].message.contains("sparc64-unknown-linux-gnu"));
    assert_eq!(diagnostics[0].package, Some(pkg_id("native-mod")));
}

/// A copy-paste duplicate triple in a hand-maintained napi.targets/
/// [tool.maturin].targets list must not produce two identical
/// PlatformTarget entries -- that would produce duplicate CI matrix
/// jobs racing on the same artifact upload. The duplicate is dropped
/// (first occurrence wins) and reported as a warning diagnostic.
#[test]
fn assemble_platform_target_group_dedupes_duplicate_triple() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("package.json"),
        r#"{"napi":{"targets":["aarch64-apple-darwin","x86_64-apple-darwin","aarch64-apple-darwin"]}}"#,
    )
    .unwrap();

    let pkg_json_val = parse_package_json(&tmp.path().join("package.json")).unwrap();
    let pyproject_val = parse_pyproject_toml(&tmp.path().join("pyproject.toml")).unwrap();

    let (group, diagnostics) = assemble_platform_target_group(
        tmp.path(),
        "native-mod",
        "native-mod",
        &pkg_id("native-mod"),
        pkg_json_val.as_ref(),
        pyproject_val.as_ref(),
    )
    .unwrap();
    let group = group.expect("group must be present");
    assert_eq!(
        group.targets.len(),
        2,
        "the duplicate triple must be dropped, not produce a second entry; got: {:?}",
        group.targets.iter().map(|t| &t.triple).collect::<Vec<_>>()
    );
    assert_eq!(
        diagnostics
            .iter()
            .filter(|d| d.code == DiagnosticCode::DuplicatePlatformTriple)
            .count(),
        1,
        "expected exactly one DuplicatePlatformTriple diagnostic, got: {diagnostics:?}"
    );
}

/// Napi.targets = [] (present, explicitly empty) produces a
/// present-but-empty group, not None.
#[test]
fn assemble_platform_target_group_empty_array_is_present_not_absent() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("package.json"), r#"{"napi":{"targets":[]}}"#).unwrap();

    let pkg_json_val = parse_package_json(&tmp.path().join("package.json")).unwrap();
    let pyproject_val = parse_pyproject_toml(&tmp.path().join("pyproject.toml")).unwrap();

    let (group, diagnostics) = assemble_platform_target_group(
        tmp.path(),
        "native-mod",
        "native-mod",
        &pkg_id("native-mod"),
        pkg_json_val.as_ref(),
        pyproject_val.as_ref(),
    )
    .unwrap();
    let group = group.expect("an explicitly empty napi.targets must still produce a group");
    assert_eq!(group.kind, PlatformTargetKind::Napi);
    assert_eq!(group.source, "napi.targets");
    assert!(group.targets.is_empty());
    assert!(diagnostics.is_empty());
}

fn release_artifact(name: &str, target: &str, asset: &str) -> ReleaseArtifactInput {
    ReleaseArtifactInput {
        id: pkg_id(name),
        name: name.to_string(),
        dir_rel: format!("crates/{name}"),
        target: target.to_string(),
        asset_name: asset.to_string(),
    }
}

// MX-OUT-02: a package's targets are sorted by triple, then by artifact name when two share a triple.
#[test]
fn two_release_artifacts_on_one_triple_sort_by_artifact_name() {
    let mut report = build_matrix_report(&[], None).unwrap();
    add_release_artifact_groups(
        &mut report,
        &[
            release_artifact("core", "x86_64-unknown-linux-gnu", "zz.tar.gz"),
            release_artifact("core", "x86_64-unknown-linux-gnu", "aa.tar.gz"),
        ],
    )
    .unwrap();
    let names: Vec<&str> = report.platform_targets["core"]
        .targets
        .iter()
        .map(|target| target.artifact_name.as_str())
        .collect();
    assert_eq!(names, ["aa.tar.gz", "zz.tar.gz"]);
}

/// An unrecognised artifact triple is
/// a warning, and a group left with no targets is dropped.
#[test]
fn add_release_artifact_groups_warns_on_an_unrecognised_triple() {
    let mut report = build_matrix_report(&[], None).unwrap();
    add_release_artifact_groups(
        &mut report,
        &[
            release_artifact("tool", "x86_64-unknown-linux-gnu", "tool.tar.gz"),
            release_artifact("other", "sparc-sun-solaris", "other.tar.gz"),
        ],
    )
    .unwrap();
    assert_eq!(report.platform_targets.keys().collect::<Vec<_>>(), ["tool"]);
    assert_eq!(report.platform_targets["tool"].targets[0].artifact_name, "tool.tar.gz");
    assert_eq!(report.diagnostics.len(), 1);
    assert_eq!(report.diagnostics[0].code, DiagnosticCode::UnrecognisedPlatformTriple);
}

/// A package cannot be both a napi/maturin platform source and a release-artifact binary.
#[test]
fn add_release_artifact_groups_rejects_a_package_with_napi_targets() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(
        tmp.path().join("package.json"),
        r#"{"napi":{"targets":["aarch64-apple-darwin"]}}"#,
    )
    .unwrap();
    let mut report = build_matrix_report(&[input("tool", tmp.path())], None).unwrap();
    let error = add_release_artifact_groups(
        &mut report,
        &[release_artifact("tool", "x86_64-unknown-linux-gnu", "tool.tar.gz")],
    )
    .unwrap_err();
    assert!(
        matches!(&error, GraphError::PlatformTargetsWithReleaseArtifacts { source_field, .. } if source_field == "napi.targets"),
        "{error}"
    );
}

#[test]
fn parse_package_json_and_pyproject_toml_tolerate_leading_utf8_bom() {
    let tmp = tempfile::tempdir().unwrap();
    let pkg_json = tmp.path().join("package.json");
    let pyproject = tmp.path().join("pyproject.toml");
    std::fs::write(
        &pkg_json,
        "\u{FEFF}{\"engines\":{\"node\":\">=20\"},\"napi\":{\"targets\":[\"aarch64-apple-darwin\"]}}",
    )
    .unwrap();
    std::fs::write(
        &pyproject,
        "\u{FEFF}[project]\nrequires-python = \">=3.11\"\n[tool.maturin]\ntargets = [\"x86_64-unknown-linux-gnu\"]\n",
    )
    .unwrap();

    let pkg_val = parse_package_json(&pkg_json).unwrap().unwrap();
    assert_eq!(read_engines_node(&pkg_json, &pkg_val).unwrap().as_deref(), Some(">=20"));
    assert_eq!(
        read_napi_targets(&pkg_json, &pkg_val).unwrap(),
        NapiTargetsField::Present(vec!["aarch64-apple-darwin".to_owned()])
    );

    let py_val = parse_pyproject_toml(&pyproject).unwrap().unwrap();
    assert_eq!(
        read_requires_python(&pyproject, &py_val).unwrap().as_deref(),
        Some(">=3.11")
    );
    assert_eq!(
        read_maturin_targets(&pyproject, &py_val).unwrap(),
        Some(vec!["x86_64-unknown-linux-gnu".to_owned()])
    );
}
