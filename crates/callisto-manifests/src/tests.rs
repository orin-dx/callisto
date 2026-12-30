use super::*;
use std::fs;
use std::path::PathBuf;
use tempfile::tempdir;

#[test]
fn open_dispatches_pyproject_toml_to_python_manifest() {
    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("pyproject.toml"),
        "[project]\nname = \"demo-pkg\"\nversion = \"1.2.3\"\n",
    )
    .unwrap();

    let decl = ManifestDecl {
        path: PathBuf::from("pyproject.toml"),
        role: ManifestRole::Canonical,
        format: ManifestFormat::PyprojectToml,
    };
    let ctx = OpenContext::bare(dir.path());

    let manifest = open(&decl, &ctx).expect("open() should dispatch PyprojectToml to PyprojectToml::open");
    assert_eq!(manifest.ecosystem(), Ecosystem::Pypi);
    assert_eq!(manifest.role(), ManifestRole::Canonical);
    assert_eq!(manifest.package_name().unwrap(), "demo-pkg");
    assert_eq!(manifest.current_version().unwrap().render(), "1.2.3");
}

mod identity_tests {
    use super::super::*;
    use std::path::Path;

    #[test]
    fn read_identity_extracts_cargo_name_and_literal_version() {
        let identity = read_identity(
            ManifestFormat::CargoToml,
            "[package]\nname = \"my-crate\"\nversion = \"1.2.3\"\n",
            Path::new("Cargo.toml"),
        )
        .unwrap();
        assert_eq!(identity.name.as_deref(), Some("my-crate"));
        assert_eq!(identity.version, Some(VersionSource::Literal("1.2.3".to_string())));
    }

    #[test]
    fn read_identity_detects_cargo_inherited_version() {
        let identity = read_identity(
            ManifestFormat::CargoToml,
            "[package]\nname = \"my-crate\"\nversion.workspace = true\n",
            Path::new("Cargo.toml"),
        )
        .unwrap();
        assert_eq!(identity.name.as_deref(), Some("my-crate"));
        assert_eq!(identity.version, Some(VersionSource::InheritedFromWorkspace));
    }

    #[test]
    fn read_identity_extracts_npm_name_and_version() {
        let identity = read_identity(
            ManifestFormat::PackageJson,
            r#"{"name":"my-pkg","version":"1.0.0"}"#,
            Path::new("package.json"),
        )
        .unwrap();
        assert_eq!(identity.name.as_deref(), Some("my-pkg"));
        assert_eq!(identity.version, Some(VersionSource::Literal("1.0.0".to_string())));
    }

    #[test]
    fn read_identity_extracts_pypi_name_via_flit_fallback() {
        let identity = read_identity(
            ManifestFormat::PyprojectToml,
            "[tool.flit.metadata]\nmodule = \"my_flit_lib\"\n",
            Path::new("pyproject.toml"),
        )
        .unwrap();
        assert_eq!(identity.name.as_deref(), Some("my_flit_lib"));
        assert_eq!(identity.version, None);
    }

    #[test]
    fn read_identity_extracts_pypi_version_via_poetry_fallback() {
        let identity = read_identity(
            ManifestFormat::PyprojectToml,
            "[tool.poetry]\nname = \"my-lib\"\nversion = \"2.0.0\"\n",
            Path::new("pyproject.toml"),
        )
        .unwrap();
        assert_eq!(identity.version, Some(VersionSource::Literal("2.0.0".to_string())));
    }

    #[test]
    fn read_identity_returns_parse_error_on_malformed_source() {
        let err = read_identity(ManifestFormat::CargoToml, "not valid = [ toml", Path::new("Cargo.toml")).unwrap_err();
        assert!(matches!(err, ManifestError::Parse { .. }));
    }

    #[test]
    fn read_napi_targets_absent_when_no_napi_key() {
        let val: serde_json::Value = serde_json::json!({"name": "pkg"});
        let result = read_napi_targets(Path::new("package.json"), &val).unwrap();
        assert_eq!(result, None);
    }

    #[test]
    fn read_napi_targets_present_array() {
        let val: serde_json::Value = serde_json::json!({"napi": {"targets": ["x86_64-apple-darwin"]}});
        let result = read_napi_targets(Path::new("package.json"), &val).unwrap();
        assert_eq!(result, Some(vec!["x86_64-apple-darwin".to_string()]));
    }

    #[test]
    fn read_napi_targets_errors_on_non_array() {
        let val: serde_json::Value = serde_json::json!({"napi": {"targets": "not-an-array"}});
        let result = read_napi_targets(Path::new("package.json"), &val);
        assert!(result.is_err());
    }

    #[test]
    fn read_napi_targets_errors_on_non_string_entries() {
        let val: serde_json::Value = serde_json::json!({"napi": {"targets": ["x64", 42]}});
        let result = read_napi_targets(Path::new("package.json"), &val);
        assert!(result.is_err());
    }
}

#[test]
fn version_files_add_workspace_candidates_only_for_cargo() {
    let dir = tempdir().unwrap();
    fs::create_dir_all(dir.path().join("p")).unwrap();
    fs::write(
        dir.path().join("p/Cargo.toml"),
        "[package]\nname = \"p\"\nversion.workspace = true\n",
    )
    .unwrap();
    assert_eq!(
        version_files(dir.path(), Ecosystem::Cargo, Path::new("p/Cargo.toml")).unwrap(),
        [PathBuf::from("p/Cargo.toml"), PathBuf::from("Cargo.toml")]
    );
    for (ecosystem, manifest) in [
        (Ecosystem::Npm, "p/package.json"),
        (Ecosystem::Pypi, "p/pyproject.toml"),
    ] {
        assert_eq!(
            version_files(dir.path(), ecosystem, Path::new(manifest)).unwrap(),
            [PathBuf::from(manifest)]
        );
    }
}
