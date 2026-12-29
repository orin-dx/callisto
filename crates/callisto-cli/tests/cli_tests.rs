/// Integration test verifying that `callisto add` selects the non-interactive
/// error path when stdin is not a terminal and no `--package` flags are given.
///
/// This test pipes `/dev/null` as stdin (no TTY) and invokes the real binary,
/// which must reject the invocation with E214 rather than open a wizard.
///
/// The binary is located via the `CARGO_BIN_EXE_callisto` env var that Cargo
/// injects at test compile time, so no hard-coded path is needed.
#[test]
fn test_add_non_interactive_via_pipe() {
    use std::process::Stdio;
    use tempfile::TempDir;

    // Build a minimal workspace so the binary can locate a root.
    let tmp = TempDir::new().unwrap();
    let root = tmp.path();

    // callisto needs a git repo for some operations.
    callisto_fixtures::git::init_repo(root);

    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();

    // callisto.toml must exist for `load_workspace` to succeed.
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    let bin = env!("CARGO_BIN_EXE_callisto");

    // Pipe /dev/null as stdin — not a TTY.
    let stdin_file = std::fs::File::open(std::path::Path::new("/dev/null")).unwrap();

    let output = callisto_fixtures::git::fixture_command(bin)
        .args(["--cwd", &root.to_string_lossy(), "add"])
        .stdin(stdin_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("failed to spawn callisto binary");

    // The command must exit with a non-zero code (NotATty error path).
    assert!(
        !output.status.success(),
        "callisto add with piped stdin and no --package flags should fail with NotATty"
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("E214"),
        "stderr should carry the not-a-terminal code; got: {stderr}"
    );
    // The error must name the flags needed to
    // proceed non-interactively, not just say "no".
    assert!(
        stderr.contains("--package"),
        "stderr should name the --package flag needed to proceed non-interactively; got: {stderr}"
    );
}

/// `add --package name:severity` must record the
/// changeset without prompting even when both stdin and stdout are piped
/// (non-TTY), and the written entry keeps its ecosystem-qualified name.
#[test]
fn test_add_flags_path_skips_tty_check_entirely() {
    use std::process::Stdio;
    use tempfile::TempDir;

    let tmp = TempDir::new().unwrap();
    let root = tmp.path();
    callisto_fixtures::git::init_repo(root);
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/my-app\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("crates/my-app")).unwrap();
    std::fs::write(
        root.join("crates/my-app/Cargo.toml"),
        "[package]\nname = \"my-app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    // An npm package of the same name, so only the ecosystem tells them apart.
    std::fs::write(root.join("package.json"), r#"{"private":true,"workspaces":["web/*"]}"#).unwrap();
    std::fs::create_dir_all(root.join("web/my-app")).unwrap();
    std::fs::write(
        root.join("web/my-app/package.json"),
        r#"{"name":"my-app","version":"0.1.0"}"#,
    )
    .unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    let bin = env!("CARGO_BIN_EXE_callisto");
    let stdin_file = std::fs::File::open(std::path::Path::new("/dev/null")).unwrap();

    let output = callisto_fixtures::git::fixture_command(bin)
        .args([
            "--cwd",
            &root.to_string_lossy(),
            "add",
            "--package",
            "cargo/my-app:patch",
            "--summary",
            "a fix",
        ])
        .stdin(stdin_file)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("failed to spawn callisto binary");

    assert!(
        output.status.success(),
        "add --package must succeed non-interactively with piped stdin; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // The entry keeps the ecosystem-qualified name it was given.
    let written: Vec<String> = std::fs::read_dir(root.join(".changeset"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "md"))
        .filter(|path| path.file_name().is_some_and(|name| name != "README.md"))
        .map(|path| std::fs::read_to_string(path).unwrap())
        .collect();
    assert_eq!(written, ["---\ncargo/my-app: patch\n---\n\na fix\n"]);
}

/// A napi package and a maturin package that both
/// declare the same two triples must produce byte-identical platform/arch/
/// abi/hostRunner/useCross for each triple -- proving the derivation is
/// shared code, not a duplicated table. The darwin triple's abi is
/// JSON null; the linux triple's abi is a non-null string.
#[test]
fn matrix_napi_and_maturin_share_triple_derivation() {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    let root = tmp.path();
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    let napi_dir = root.join("napi-mod");
    std::fs::create_dir_all(&napi_dir).unwrap();
    std::fs::write(
        napi_dir.join("package.json"),
        r#"{"name":"napi-mod","napi":{"targets":["aarch64-apple-darwin","x86_64-unknown-linux-gnu"]}}"#,
    )
    .unwrap();

    let maturin_dir = root.join("maturin-mod");
    std::fs::create_dir_all(&maturin_dir).unwrap();
    std::fs::write(
        maturin_dir.join("pyproject.toml"),
        "[project]\nname = \"maturin-mod\"\nversion = \"0.1.0\"\n\n[tool.maturin]\ntargets = [\"aarch64-apple-darwin\", \"x86_64-unknown-linux-gnu\"]\n",
    )
    .unwrap();

    napi_crate(root, "napi-mod");
    let bin = env!("CARGO_BIN_EXE_callisto");
    let output = callisto_fixtures::git::fixture_command(bin)
        .args(["--cwd", &root.to_string_lossy(), "--format", "json", "matrix"])
        .output()
        .expect("failed to spawn callisto binary");

    assert!(
        output.status.success(),
        "matrix should exit 0; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let napi_group = &json["platformTargets"]["cargo/napi-mod"];
    let maturin_group = &json["platformTargets"]["pypi/maturin-mod"];
    assert_eq!(napi_group["kind"], "napi");
    assert_eq!(maturin_group["kind"], "maturin");
    assert_eq!(napi_group["source"], "napi.targets");
    assert_eq!(maturin_group["source"], "[tool.maturin].targets");

    let napi_targets = napi_group["targets"].as_array().unwrap();
    let maturin_targets = maturin_group["targets"].as_array().unwrap();
    assert_eq!(napi_targets.len(), 2);
    assert_eq!(maturin_targets.len(), 2);

    for (n, m) in napi_targets.iter().zip(maturin_targets.iter()) {
        assert_eq!(n["triple"], m["triple"]);
        assert_eq!(n["platform"], m["platform"]);
        assert_eq!(n["arch"], m["arch"]);
        assert_eq!(n["abi"], m["abi"]);
        assert_eq!(n["hostRunner"], m["hostRunner"]);
        assert_eq!(n["useCross"], m["useCross"]);

        if n["triple"] == "aarch64-apple-darwin" {
            assert!(n["abi"].is_null(), "darwin abi must serialize as null");
        }
        if n["triple"] == "x86_64-unknown-linux-gnu" {
            assert!(n["abi"].is_string(), "linux abi must be a non-null string");
        }
    }
}

/// Each configured `[[release.artifact]]`
/// cargo binary is a `cargo` platformTargets entry alongside napi entries.
#[test]
fn matrix_lists_release_artifact_cargo_binaries_beside_napi_targets() {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    let root = tmp.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/cli\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("crates/cli/src")).unwrap();
    std::fs::write(
        root.join("crates/cli/Cargo.toml"),
        "[package]\nname = \"tool\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(root.join("crates/cli/src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::create_dir_all(root.join("napi-mod")).unwrap();
    std::fs::write(
        root.join("napi-mod/package.json"),
        r#"{"name":"napi-mod","version":"0.1.0","napi":{"targets":["x86_64-unknown-linux-gnu"]}}"#,
    )
    .unwrap();
    std::fs::write(
        root.join("callisto.toml"),
        "[release]\nproduct-package = \"cargo/tool\"\nforge-repository = \"example/tool\"\n\n\
         [[release.artifact]]\npackage = \"cargo/tool\"\ntarget = \"x86_64-unknown-linux-musl\"\nasset-name = \"tool-musl.tar.gz\"\n\n\
         [[release.artifact]]\npackage = \"cargo/tool\"\ntarget = \"aarch64-apple-darwin\"\nasset-name = \"tool-mac.tar.gz\"\n",
    )
    .unwrap();

    napi_crate(root, "napi-mod");
    let output = callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
        .args(["--cwd", &root.to_string_lossy(), "--format", "json", "matrix"])
        .output()
        .expect("failed to spawn callisto binary");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["platformTargets"]["cargo/napi-mod"]["kind"], "napi");
    let cargo = &json["platformTargets"]["cargo/tool"];
    assert_eq!(cargo["kind"], "cargo");
    assert_eq!(cargo["source"], "[[release.artifact]]");
    let targets = cargo["targets"].as_array().unwrap();
    assert_eq!(targets.len(), 2, "{cargo}");
    assert_eq!(targets[0]["triple"], "aarch64-apple-darwin");
    assert_eq!(targets[0]["artifactName"], "tool-mac.tar.gz");
    assert_eq!(targets[0]["hostRunner"], "macos-15-intel");
    assert_eq!(targets[1]["triple"], "x86_64-unknown-linux-musl");
    assert_eq!(targets[1]["artifactName"], "tool-musl.tar.gz");
    assert_eq!(targets[1]["useCross"], true);
    assert_eq!(targets[1]["packageDir"], "crates/cli");
    assert_eq!(targets[1]["packageName"], "tool");
}

/// Two cargo artifacts on one triple are ordered by asset name, not by declaration order.
#[test]
fn matrix_orders_same_triple_cargo_artifacts_by_asset_name() {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    let root = tmp.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/cli\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("crates/cli/src")).unwrap();
    std::fs::write(
        root.join("crates/cli/Cargo.toml"),
        "[package]\nname = \"tool\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(root.join("crates/cli/src/main.rs"), "fn main() {}\n").unwrap();
    std::fs::write(
        root.join("callisto.toml"),
        "[release]\nproduct-package = \"cargo/tool\"\nforge-repository = \"example/tool\"\n\n\
         [[release.artifact]]\npackage = \"cargo/tool\"\ntarget = \"x86_64-unknown-linux-gnu\"\nasset-name = \"tool-z.tar.gz\"\n\n\
         [[release.artifact]]\npackage = \"cargo/tool\"\ntarget = \"x86_64-unknown-linux-gnu\"\nasset-name = \"tool-a.tar.gz\"\n",
    )
    .unwrap();

    let output = callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
        .args(["--cwd", &root.to_string_lossy(), "--format", "json", "matrix"])
        .output()
        .expect("failed to spawn callisto binary");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let names: Vec<&str> = json["platformTargets"]["cargo/tool"]["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["artifactName"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["tool-a.tar.gz", "tool-z.tar.gz"], "{json}");
}

/// A cargo `[[release.artifact]]` naming no workspace package is a warning, not a silent drop.
#[test]
fn matrix_warns_on_a_release_artifact_with_an_unknown_package() {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    let root = tmp.path();
    std::fs::write(
        root.join("Cargo.toml"),
        "[workspace]\nmembers = [\"tool\"]\nresolver = \"2\"\n",
    )
    .unwrap();
    std::fs::create_dir_all(root.join("tool/src")).unwrap();
    std::fs::write(
        root.join("tool/Cargo.toml"),
        "[package]\nname = \"tool\"\nversion = \"1.0.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::write(
        root.join("callisto.toml"),
        "[release]\nproduct-package = \"cargo/tool\"\nforge-repository = \"example/tool\"\n\n\
         [[release.artifact]]\npackage = \"cargo/missing\"\ntarget = \"x86_64-unknown-linux-gnu\"\nasset-name = \"missing.tar.gz\"\n",
    )
    .unwrap();

    let output = callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
        .args(["--cwd", &root.to_string_lossy(), "--format", "json", "matrix"])
        .output()
        .expect("failed to spawn callisto binary");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(json["platformTargets"], serde_json::json!({}));
    let diagnostics = json["diagnostics"].as_array().unwrap();
    assert_eq!(diagnostics.len(), 1, "{json}");
    assert_eq!(diagnostics[0]["code"], "unknown-package");
    assert_eq!(diagnostics[0]["severity"], "warning");
    let message = diagnostics[0]["message"].as_str().unwrap();
    assert!(
        message.contains("cargo/missing") && message.contains("missing.tar.gz"),
        "{message}"
    );
}

/// Npm-only, python-only, and dual-manifest
/// packages each produce the exact runtimeVersions shape the spec pins.
#[test]
fn matrix_runtime_versions_npm_python_and_dual_manifest() {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    let root = tmp.path();
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    let npm_dir = root.join("npm-only");
    std::fs::create_dir_all(&npm_dir).unwrap();
    std::fs::write(
        npm_dir.join("package.json"),
        r#"{"name":"npm-only","engines":{"node":">=20.0.0"}}"#,
    )
    .unwrap();

    let py_dir = root.join("py-only");
    std::fs::create_dir_all(&py_dir).unwrap();
    std::fs::write(
        py_dir.join("pyproject.toml"),
        "[project]\nname = \"py-only\"\nversion = \"0.1.0\"\nrequires-python = \">=3.9\"\n",
    )
    .unwrap();

    let dual_dir = root.join("dual-pkg");
    std::fs::create_dir_all(&dual_dir).unwrap();
    std::fs::write(
        dual_dir.join("package.json"),
        r#"{"name":"dual-pkg","engines":{"node":">=20.0.0"}}"#,
    )
    .unwrap();
    std::fs::write(
        dual_dir.join("pyproject.toml"),
        "[project]\nname = \"dual-pkg\"\nversion = \"0.1.0\"\nrequires-python = \">=3.9\"\n",
    )
    .unwrap();

    let bin = env!("CARGO_BIN_EXE_callisto");
    let output = callisto_fixtures::git::fixture_command(bin)
        .args(["--cwd", &root.to_string_lossy(), "--format", "json", "matrix"])
        .output()
        .expect("failed to spawn callisto binary");
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();

    assert_eq!(
        json["runtimeVersions"]["npm/npm-only"],
        serde_json::json!([{"ecosystem":"npm","field":"engines.node","range":">=20.0.0"}])
    );
    assert_eq!(
        json["runtimeVersions"]["pypi/py-only"],
        serde_json::json!([{"ecosystem":"python","field":"requires-python","range":">=3.9"}])
    );
    assert_eq!(
        json["runtimeVersions"]["npm/dual-pkg"],
        serde_json::json!([
            {"ecosystem":"npm","field":"engines.node","range":">=20.0.0"},
            {"ecosystem":"python","field":"requires-python","range":">=3.9"}
        ])
    );
}

/// --package restricts output to exactly one package's entries, in
/// BOTH platformTargets and runtimeVersions. An unknown --package
/// name exits 1 and names the package in stderr, never a structurally valid
/// empty report on stdout.
#[test]
fn matrix_package_filter_and_unknown_package_via_binary() {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    let root = tmp.path();
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    for name in ["pkg-a", "pkg-b"] {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("package.json"),
            format!(
                r#"{{"name":"{name}","napi":{{"targets":["aarch64-apple-darwin"]}},"engines":{{"node":">=20.0.0"}}}}"#
            ),
        )
        .unwrap();
    }

    napi_crate(root, "pkg-a");
    napi_crate(root, "pkg-b");
    let bin = env!("CARGO_BIN_EXE_callisto");

    let filtered = callisto_fixtures::git::fixture_command(bin)
        .args([
            "--cwd",
            &root.to_string_lossy(),
            "--format",
            "json",
            "matrix",
            "--package",
            "cargo/pkg-a",
        ])
        .output()
        .unwrap();
    assert!(filtered.status.success());
    let json: serde_json::Value = serde_json::from_slice(&filtered.stdout).unwrap();
    assert!(json["platformTargets"].get("cargo/pkg-a").is_some());
    assert!(json["platformTargets"].get("cargo/pkg-b").is_none());
    assert!(
        json["runtimeVersions"].get("cargo/pkg-a").is_some(),
        "runtimeVersions must include pkg-a"
    );
    assert!(
        json["runtimeVersions"].get("cargo/pkg-b").is_none(),
        "runtimeVersions must exclude pkg-b"
    );

    let unknown = callisto_fixtures::git::fixture_command(bin)
        .args([
            "--cwd",
            &root.to_string_lossy(),
            "--format",
            "json",
            "matrix",
            "--package",
            "cargo/does-not-exist",
        ])
        .output()
        .unwrap();
    assert!(!unknown.status.success(), "unknown --package must exit non-zero");
    let stderr = String::from_utf8_lossy(&unknown.stderr);
    assert!(
        stderr.contains("does-not-exist"),
        "stderr must name the unknown package: {stderr}"
    );
    assert!(stderr.contains("E102"), "an unknown --package is E102: {stderr}");
    assert!(
        serde_json::from_slice::<serde_json::Value>(&unknown.stdout).is_err() || unknown.stdout.is_empty(),
        "no valid MatrixReport JSON must be printed to stdout on error"
    );
}

/// PlatformTargets/runtimeVersions keys and each group's targets[]
/// are lexicographically ordered across 3+ packages. An explicitly
/// empty napi.targets = [] still produces a present platformTargets entry.
#[test]
fn matrix_orders_keys_lexicographically_across_three_packages() {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    let root = tmp.path();
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    let zeta = root.join("zeta");
    std::fs::create_dir_all(&zeta).unwrap();
    std::fs::write(
        zeta.join("package.json"),
        r#"{"name":"zeta","napi":{"targets":["x86_64-unknown-linux-gnu","aarch64-apple-darwin"]}}"#,
    )
    .unwrap();

    let alpha = root.join("alpha");
    std::fs::create_dir_all(&alpha).unwrap();
    std::fs::write(alpha.join("package.json"), r#"{"name":"alpha","napi":{"targets":[]}}"#).unwrap();

    let mid = root.join("mid");
    std::fs::create_dir_all(&mid).unwrap();
    std::fs::write(
        mid.join("package.json"),
        r#"{"name":"mid","napi":{"targets":["aarch64-apple-darwin"]}}"#,
    )
    .unwrap();

    napi_crate(root, "zeta");
    napi_crate(root, "mid");
    let bin = env!("CARGO_BIN_EXE_callisto");
    let output = callisto_fixtures::git::fixture_command(bin)
        .args(["--cwd", &root.to_string_lossy(), "--format", "json", "matrix"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let keys: Vec<&String> = json["platformTargets"].as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        vec!["cargo/mid", "cargo/zeta", "npm/alpha"],
        "keys must be lexicographically ordered"
    );

    // Alpha's entry is present-but-empty, not absent.
    assert_eq!(json["platformTargets"]["npm/alpha"]["targets"], serde_json::json!([]));

    // Within zeta's group, targets[] must be ascending by triple.
    let zeta_triples: Vec<String> = json["platformTargets"]["cargo/zeta"]["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["triple"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        zeta_triples,
        vec![
            "aarch64-apple-darwin".to_string(),
            "x86_64-unknown-linux-gnu".to_string()
        ]
    );
}

/// A workspace with no relevant manifests anywhere produces exactly
/// {"schemaVersion":3,"platformTargets":{},"runtimeVersions":{}} with no
/// "diagnostics" key, and exits 0.
#[test]
fn matrix_empty_workspace_produces_exact_empty_report_shape() {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    let root = tmp.path();
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    let bin = env!("CARGO_BIN_EXE_callisto");
    let output = callisto_fixtures::git::fixture_command(bin)
        .args(["--cwd", &root.to_string_lossy(), "--format", "json", "matrix"])
        .output()
        .unwrap();
    assert!(output.status.success());

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "schemaVersion": 3,
            "command": "matrix",
            "dryRun": false,
            "platformTargets": {},
            "runtimeVersions": {}
        })
    );
    assert!(
        json.as_object().unwrap().get("diagnostics").is_none(),
        "diagnostics key must be entirely absent when empty"
    );
}

/// A package with one recognised and one
/// unrecognised triple, plus a second package with only a recognised triple,
/// must exit 0, report exactly one UnrecognisedPlatformTriple diagnostic,
/// exclude the bad triple from every targets[] array, and keep every other
/// recognised triple (from both packages) present.
#[test]
fn matrix_unrecognised_triple_end_to_end_diagnostic_contract() {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    let root = tmp.path();
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    let mixed_dir = root.join("mixed-mod");
    std::fs::create_dir_all(&mixed_dir).unwrap();
    std::fs::write(
        mixed_dir.join("package.json"),
        r#"{"name":"mixed-mod","napi":{"targets":["aarch64-apple-darwin","sparc64-unknown-linux-gnu"]}}"#,
    )
    .unwrap();

    let clean_dir = root.join("clean-mod");
    std::fs::create_dir_all(&clean_dir).unwrap();
    std::fs::write(
        clean_dir.join("package.json"),
        r#"{"name":"clean-mod","napi":{"targets":["x86_64-unknown-linux-gnu"]}}"#,
    )
    .unwrap();

    napi_crate(root, "mixed-mod");
    napi_crate(root, "clean-mod");
    let bin = env!("CARGO_BIN_EXE_callisto");
    let output = callisto_fixtures::git::fixture_command(bin)
        .args(["--cwd", &root.to_string_lossy(), "--format", "json", "matrix"])
        .output()
        .expect("failed to spawn callisto binary");

    assert!(
        output.status.success(),
        "an unrecognised triple must not fail the call; stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();

    let diagnostics = json["diagnostics"].as_array().expect("diagnostics must be an array");
    assert_eq!(diagnostics.len(), 1, "exactly one diagnostic expected: {diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "unrecognised-platform-triple");

    let all_triples: Vec<String> = json["platformTargets"]
        .as_object()
        .unwrap()
        .values()
        .flat_map(|group| group["targets"].as_array().unwrap().iter())
        .map(|t| t["triple"].as_str().unwrap().to_string())
        .collect();
    assert!(
        !all_triples.contains(&"sparc64-unknown-linux-gnu".to_string()),
        "the bad triple must not appear in any targets[] triple field: {all_triples:?}"
    );

    let mixed_triples: Vec<String> = json["platformTargets"]["cargo/mixed-mod"]["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["triple"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(mixed_triples, vec!["aarch64-apple-darwin".to_string()]);

    let clean_triples: Vec<String> = json["platformTargets"]["cargo/clean-mod"]["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["triple"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(clean_triples, vec!["x86_64-unknown-linux-gnu".to_string()]);
}

/// `--format text` and bare invocation (no --format flag)
/// must both exit 0 and produce identical non-empty, non-JSON stdout.
#[test]
fn matrix_text_format_and_bare_invocation_match_and_are_non_json() {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    let root = tmp.path();
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();

    let dir = root.join("native-mod");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("package.json"),
        r#"{"name":"native-mod","napi":{"targets":["aarch64-apple-darwin"]},"engines":{"node":">=20.0.0"}}"#,
    )
    .unwrap();

    napi_crate(root, "native-mod");
    let bin = env!("CARGO_BIN_EXE_callisto");

    let explicit_text = callisto_fixtures::git::fixture_command(bin)
        .args(["--cwd", &root.to_string_lossy(), "--format", "text", "matrix"])
        .output()
        .unwrap();
    assert!(explicit_text.status.success());

    let bare = callisto_fixtures::git::fixture_command(bin)
        .args(["--cwd", &root.to_string_lossy(), "matrix"])
        .output()
        .unwrap();
    assert!(bare.status.success());

    for output in [&explicit_text, &bare] {
        assert!(!output.stdout.is_empty(), "output must not be empty");
        assert!(
            serde_json::from_slice::<serde_json::Value>(&output.stdout).is_err(),
            "output must not parse as JSON"
        );
    }

    assert_eq!(
        explicit_text.stdout, bare.stdout,
        "--format text and the bare (no-flag) invocation must produce identical output"
    );
}

/// A split napi layout (npm package and addon crate in different dirs) carries the crate's
/// `manifestPath`; with no matching crate the matrix fails with E204.
#[test]
fn matrix_resolves_a_split_napi_crate_manifest_path() {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    let root = tmp.path();
    std::fs::write(root.join("Cargo.toml"), "[workspace]\nmembers = []\nresolver = \"2\"\n").unwrap();
    std::fs::write(root.join("callisto.toml"), "").unwrap();
    std::fs::create_dir_all(root.join("packages/napi")).unwrap();
    std::fs::write(
        root.join("packages/napi/package.json"),
        r#"{"name":"@scope/napi","version":"0.1.0","napi":{"binaryName":"scope_binding","targets":["x86_64-unknown-linux-gnu"]}}"#,
    )
    .unwrap();

    let missing = run_matrix_json(root);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("E204"));

    std::fs::create_dir_all(root.join("crates/scope-binding")).unwrap();
    napi_crate(root, "crates/scope-binding");

    let output = run_matrix_json(root);
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let target = &json["platformTargets"]["npm/@scope/napi"]["targets"][0];
    assert_eq!(target["packageDir"], "packages/napi");
    assert_eq!(target["manifestPath"], "crates/scope-binding/Cargo.toml");
}

/// Makes `dir` a napi addon crate as well as an npm package, as napi-rs's template does.
fn napi_crate(root: &std::path::Path, dir: &str) {
    let name = dir.rsplit('/').next().unwrap();
    std::fs::write(
        root.join(dir).join("Cargo.toml"),
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[lib]\ncrate-type = [\"cdylib\"]\n\n[dependencies]\nnapi = \"3\"\n"),
    )
    .unwrap();
    let manifest = root.join("Cargo.toml");
    let workspace = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        &manifest,
        workspace.replacen("members = [", &format!("members = [\"{dir}\", "), 1),
    )
    .unwrap();
}

fn base_workspace() -> tempfile::TempDir {
    let tmp = tempfile::TempDir::new().unwrap();
    callisto_fixtures::git::init_repo(tmp.path());
    std::fs::write(
        tmp.path().join("Cargo.toml"),
        "[workspace]\nmembers = []\nresolver = \"2\"\n",
    )
    .unwrap();
    std::fs::write(tmp.path().join("callisto.toml"), "").unwrap();
    tmp
}

fn run_matrix_json(root: &std::path::Path) -> std::process::Output {
    callisto_fixtures::git::fixture_command(env!("CARGO_BIN_EXE_callisto"))
        .args(["--cwd", &root.to_string_lossy(), "--format", "json", "matrix"])
        .output()
        .unwrap()
}

fn assert_error_exit_no_report(output: &std::process::Output) {
    assert!(!output.status.success(), "expected non-zero exit");
    assert!(
        serde_json::from_slice::<serde_json::Value>(&output.stdout).is_err() || output.stdout.is_empty(),
        "no MatrixReport JSON must be printed to stdout on error"
    );
}

/// `--format json`'s error envelope must carry `command` (the subcommand
/// that was actually parsed, here `"matrix"`) and an `error.path` key
/// (`null` for an error that carries no structured filesystem path), not
/// just `schemaVersion`/`error.code`/`error.message`/`error.help`.
#[test]
fn json_error_envelope_carries_command_and_path_keys() {
    let tmp = base_workspace();
    let dir = tmp.path().join("conflict-pkg");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("package.json"),
        r#"{"name":"conflict-pkg","napi":{"targets":["aarch64-apple-darwin"]}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("pyproject.toml"),
        "[project]\nname = \"conflict-pkg\"\nversion = \"0.1.0\"\n\n[tool.maturin]\ntargets = [\"x86_64-unknown-linux-gnu\"]\n",
    )
    .unwrap();

    let output = run_matrix_json(tmp.path());
    assert_error_exit_no_report(&output);

    let json: serde_json::Value =
        serde_json::from_slice(&output.stderr).expect("stderr must be one JSON error envelope");
    assert_eq!(json["command"], "matrix", "got: {json}");
    assert_eq!(json["schemaVersion"], 1, "got: {json}");
    assert!(json["error"]["code"].is_string(), "got: {json}");
    assert!(json["error"]["message"].is_string(), "got: {json}");
    assert!(
        json["error"]["path"].is_null(),
        "this error carries no structured path; got: {json}"
    );
}

/// A package declaring both napi.targets and [tool.maturin].targets
/// exits 1 via GraphError::ConflictingPlatformTargetSources (E118), naming
/// the package and both source field names.
#[test]
fn matrix_conflicting_platform_target_sources_exits_1() {
    let tmp = base_workspace();
    let dir = tmp.path().join("conflict-pkg");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("package.json"),
        r#"{"name":"conflict-pkg","napi":{"targets":["aarch64-apple-darwin"]}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("pyproject.toml"),
        "[project]\nname = \"conflict-pkg\"\nversion = \"0.1.0\"\n\n[tool.maturin]\ntargets = [\"x86_64-unknown-linux-gnu\"]\n",
    )
    .unwrap();

    let output = run_matrix_json(tmp.path());
    assert_error_exit_no_report(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("conflict-pkg"),
        "stderr must name the package: {stderr}"
    );
    assert!(
        stderr.contains("napi.targets"),
        "stderr must name napi_source: {stderr}"
    );
    assert!(
        stderr.contains("[tool.maturin].targets"),
        "stderr must name maturin_source: {stderr}"
    );
}

/// Malformed pyproject.toml (unterminated string) exits 1. The
/// directory also carries a valid, name-bearing package.json so it
/// registers via npm -- ignore_walk.rs silently drops a directory whose
/// SOLE manifest is a malformed pyproject.toml, so without this co-located
/// package.json matrix() would never reach the malformed file at all.
#[test]
fn matrix_malformed_pyproject_toml_exits_1() {
    let tmp = base_workspace();
    let dir = tmp.path().join("bad-py");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("package.json"), r#"{"name":"bad-py"}"#).unwrap();
    std::fs::write(
        dir.join("pyproject.toml"),
        "[tool.maturin]\ntargets = [\"unterminated\n",
    )
    .unwrap();

    let output = run_matrix_json(tmp.path());
    assert_error_exit_no_report(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("pyproject.toml"),
        "stderr must name the malformed path: {stderr}"
    );
}

/// Malformed package.json (trailing comma) exits 1. The directory
/// also carries a valid, name-bearing pyproject.toml so it registers via
/// python -- mirroring the registration workaround for the JSON side
/// of the same read pass.
#[test]
fn matrix_malformed_package_json_exits_1() {
    let tmp = base_workspace();
    let dir = tmp.path().join("bad-js");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("pyproject.toml"),
        "[project]\nname = \"bad-js\"\nversion = \"0.1.0\"\n",
    )
    .unwrap();
    std::fs::write(dir.join("package.json"), r#"{"napi":{"targets":["a",]}}"#).unwrap();

    let output = run_matrix_json(tmp.path());
    assert_error_exit_no_report(&output);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("package.json"),
        "stderr must name the malformed path: {stderr}"
    );
}

/// Napi.targets present but not an array (a bare string) exits 1.
/// The package.json itself carries a valid "name" field so it registers on
/// its own -- ignore_walk.rs's package.json registration only requires a
/// valid top-level "name" key, independent of napi.targets' own validity.
#[test]
fn matrix_napi_targets_wrong_type_exits_1() {
    let tmp = base_workspace();
    let dir = tmp.path().join("wrong-type");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("package.json"),
        r#"{"name":"wrong-type","napi":{"targets":"aarch64-apple-darwin"}}"#,
    )
    .unwrap();

    let output = run_matrix_json(tmp.path());
    assert_error_exit_no_report(&output);
}

/// [tool.maturin].targets present but a bare string,
/// not an array. The pyproject.toml carries a valid [project].name so it
/// registers on its own via the locator, independent of the
/// package.json-co-location workaround used by the two tests above.
#[test]
fn matrix_maturin_targets_wrong_type_exits_1() {
    let tmp = base_workspace();
    let dir = tmp.path().join("maturin-wrong-type");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("pyproject.toml"),
        "[project]\nname = \"maturin-wrong-type\"\nversion = \"0.1.0\"\n\n[tool.maturin]\ntargets = \"x86_64-unknown-linux-gnu\"\n",
    )
    .unwrap();

    let output = run_matrix_json(tmp.path());
    assert_error_exit_no_report(&output);
}

/// engines.node present but a JSON number, not a
/// string. The package.json carries a valid "name" field so it registers
/// on its own.
#[test]
fn matrix_engines_node_wrong_type_exits_1() {
    let tmp = base_workspace();
    let dir = tmp.path().join("engines-wrong-type");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("package.json"),
        r#"{"name":"engines-wrong-type","engines":{"node":20}}"#,
    )
    .unwrap();

    let output = run_matrix_json(tmp.path());
    assert_error_exit_no_report(&output);
}

/// MX-ERR-06: every wrong-typed declaration exits exactly 1 with E012 naming the manifest, and prints no report.
/// A non-string entry inside an otherwise valid target list is wrong-typed too.
#[test]
fn matrix_wrong_typed_declarations_exit_1_with_e012_naming_the_manifest() {
    let cases: [(&str, &str); 5] = [
        ("package.json", r#"{"name":"w","napi":{"targets":[1]}}"#),
        ("package.json", r#"{"name":"w","engines":{"node":20}}"#),
        (
            "pyproject.toml",
            "[project]\nname = \"w\"\nversion = \"0.1.0\"\nrequires-python = 3\n",
        ),
        (
            "pyproject.toml",
            "[project]\nname = \"w\"\nversion = \"0.1.0\"\n\n[tool.maturin]\ntargets = [1]\n",
        ),
        (
            "pyproject.toml",
            "[project]\nname = \"w\"\nversion = \"0.1.0\"\n\n[tool.maturin]\ntargets = \"x86_64-unknown-linux-gnu\"\n",
        ),
    ];
    for (file, content) in cases {
        let tmp = base_workspace();
        let dir = tmp.path().join("w");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(file), content).unwrap();

        let output = run_matrix_json(tmp.path());
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{content}: {stderr}");
        assert!(stderr.contains("E012"), "{content}: {stderr}");
        assert!(stderr.contains(file), "{content}: {stderr}");
        assert!(output.stdout.is_empty(), "{content}: stdout must stay empty on error");
    }
}

/// MX-DISC-02: a package declaring neither platform targets nor a runtime range has no entry in either map.
#[test]
fn matrix_package_declaring_nothing_has_no_entry() {
    let tmp = base_workspace();
    let dir = tmp.path().join("plain");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("package.json"), r#"{"name":"plain","version":"1.0.0"}"#).unwrap();

    let output = run_matrix_json(tmp.path());
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(report["platformTargets"].get("npm/plain").is_none(), "{report}");
    assert!(report["runtimeVersions"].get("npm/plain").is_none(), "{report}");
}
