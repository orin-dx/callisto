use super::*;

/// Every JSON error object must have `"code"`, `"message"`, `"help"`, and
/// `"path"` keys, plus a top-level `"command"`, regardless of which
/// variant is serialized.
fn assert_envelope_shape(command: &str, json: &serde_json::Value) {
    assert_eq!(
        json["schemaVersion"],
        serde_json::json!(callisto_model::SCHEMA_VERSION),
        "schemaVersion must be present and match SCHEMA_VERSION"
    );
    assert_eq!(
        json["command"],
        serde_json::json!(command),
        "command must be present and match"
    );
    assert!(json["dryRun"].is_boolean(), "dryRun must be present, got: {json}");
    let error = &json["error"];
    assert!(
        error.is_object(),
        "top-level 'error' key must be an object, got: {error:?}"
    );
    assert!(
        error["code"].is_string(),
        "error.code must always be a string, got: {:?}",
        error["code"]
    );
    assert!(
        error["message"].is_string(),
        "error.message must always be a string, got: {:?}",
        error["message"]
    );
    // help/path are present as keys always; each value is either a string or null
    assert!(
        error["help"].is_string() || error["help"].is_null(),
        "error.help must be a string or null, got: {:?}",
        error["help"]
    );
    assert!(
        error["path"].is_string() || error["path"].is_null(),
        "error.path must be a string or null, got: {:?}",
        error["path"]
    );
}

#[test]
fn exit_kind_is_usage_only_for_flag_input_errors() {
    assert_eq!(CliError::AddSummaryEmpty.exit_kind(), ExitKind::Usage);
    assert_eq!(CliError::PreNotActive.exit_kind(), ExitKind::Runtime);
    let bare = ConfigError::BareReference {
        context: "--package".to_owned(),
        given: "a".to_owned(),
    };
    assert_eq!(CliError::Graph(GraphError::Config(bare)).exit_kind(), ExitKind::Usage);
}

#[test]
fn from_io_error_wraps_source_with_no_path() {
    let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "file not found");
    let err: CliError = io_err.into();
    match err {
        CliError::Io { source, path } => {
            assert_eq!(source.kind(), std::io::ErrorKind::NotFound);
            assert!(path.is_none(), "blanket From<io::Error> must not synthesize a path");
        }
        other => panic!("expected CliError::Io, got: {other:?}"),
    }
}

#[test]
fn format_error_json_typed_variant_has_stable_envelope() {
    let err = CliError::AddSummaryEmpty;
    let json = format_error_json("add", false, &err);
    assert_envelope_shape("add", &json);
    assert_eq!(json["error"]["code"], "E275");
    assert_eq!(json["error"]["message"], "--summary cannot be empty");
    assert!(json["error"]["help"].is_string());
    assert!(json["error"]["path"].is_null(), "AddSummaryEmpty carries no path");
}

#[test]
fn format_error_json_not_a_tty_includes_code_and_help() {
    let err = CliError::NotATty {
        missing: vec!["--package", "--summary"],
    };
    let json = format_error_json("add", false, &err);
    assert_envelope_shape("add", &json);
    assert_eq!(json["error"]["code"], "E214");
    assert!(
        !json["error"]["message"].as_str().unwrap().is_empty(),
        "message must be non-empty"
    );
    let help = json["error"]["help"].as_str().expect("NotATty must have help text");
    assert!(
        help.contains("--package <ecosystem>/<name>:<severity>") && help.contains("--summary <text>"),
        "help should show both flags; got: {help}"
    );
}

/// The message names exactly the flags that were not given.
#[test]
fn not_a_tty_message_names_every_missing_flag() {
    let both = CliError::NotATty {
        missing: vec!["--package", "--summary"],
    };
    assert!(both.to_string().ends_with("missing: --package, --summary"), "{both}");
    let one = CliError::NotATty {
        missing: vec!["--package"],
    };
    assert!(one.to_string().ends_with("missing: --package"), "{one}");
}

#[test]
fn format_error_json_io_error_includes_code_help_and_path() {
    let err = CliError::Io {
        source: std::io::Error::new(std::io::ErrorKind::NotFound, "file missing"),
        path: Some(std::path::PathBuf::from("/some/path")),
    };
    let json = format_error_json("status", false, &err);
    assert_envelope_shape("status", &json);
    assert_eq!(json["error"]["code"], "E213");
    assert!(
        json["error"]["message"].as_str().unwrap().contains("/some/path"),
        "I/O error message should include the path"
    );
    assert_eq!(
        json["error"]["path"], "/some/path",
        "error.path must carry the structured path, not just the message text"
    );
    let help = json["error"]["help"].as_str().expect("Io must have help text");
    assert!(
        help.contains("path exists"),
        "help should reference path existence check; got: {help}"
    );
}

#[test]
fn format_error_json_carries_the_path_of_wrapped_graph_and_config_errors() {
    let init_io = CliError::Graph(GraphError::InitIo {
        path: std::path::PathBuf::from("/ws/callisto.toml"),
        message: "denied".to_owned(),
    });
    let json = format_error_json("init", false, &init_io);
    assert_envelope_shape("init", &json);
    assert_eq!(json["error"]["code"], "E278");
    assert_eq!(json["error"]["path"], "/ws/callisto.toml");

    let exists = CliError::Graph(GraphError::InitAlreadyInitialized {
        path: std::path::PathBuf::from("/ws/callisto.toml"),
    });
    assert_eq!(
        format_error_json("init", false, &exists)["error"]["path"],
        "/ws/callisto.toml"
    );

    let workflow = CliError::Graph(GraphError::InitWorkflowExists {
        path: std::path::PathBuf::from("/ws/.github/workflows/release.yml"),
    });
    assert_eq!(
        format_error_json("init", false, &workflow)["error"]["path"],
        "/ws/.github/workflows/release.yml"
    );

    let config = CliError::Config(ConfigError::Read {
        path: std::path::PathBuf::from("/ws/callisto.toml"),
        message: "denied".to_owned(),
    });
    assert_eq!(
        format_error_json("status", false, &config)["error"]["path"],
        "/ws/callisto.toml"
    );

    assert!(format_error_json("add", false, &CliError::AddSummaryEmpty)["error"]["path"].is_null());
}

/// Structural consistency: two different error variants must produce the same
/// top-level key set (code + message + help always present).
#[test]
fn format_error_json_structure_is_consistent_across_variants() {
    let errors: &[CliError] = &[
        CliError::AddSummaryEmpty,
        CliError::NotATty {
            missing: vec!["--package"],
        },
    ];
    let jsons: Vec<serde_json::Value> = errors.iter().map(|e| format_error_json("add", false, e)).collect();
    for json in &jsons {
        assert_envelope_shape("add", json);
    }
    // Both must have the same top-level keys
    let keys_0: std::collections::BTreeSet<String> = jsons[0]["error"].as_object().unwrap().keys().cloned().collect();
    let keys_1: std::collections::BTreeSet<String> = jsons[1]["error"].as_object().unwrap().keys().cloned().collect();
    assert_eq!(keys_0, keys_1, "All error variants must produce the same JSON key set");
}

#[test]
fn typed_release_errors_carry_code_and_help() {
    let errors = [
        CliError::ReleaseNoArtifactSlots,
        CliError::ReleaseNoSealablePublishes { ecosystem: "npm" },
        CliError::DryRunRefused {
            command: "release pack-npm",
        },
        CliError::ReleaseManifestSourceNotGit,
        CliError::ReleaseArtifactNotRegularFile {
            asset: "x".to_owned(),
            dir: "x".to_owned(),
        },
        CliError::ReleaseArtifactEscapesDirectory {
            asset: "x".to_owned(),
            dir: "x".to_owned(),
        },
        CliError::ReleaseManifestInvalid { detail: "x".to_owned() },
        CliError::ReleaseCommitInvalid {
            raw: "x".to_owned(),
            detail: "x".to_owned(),
        },
        CliError::ReleaseDecisionOutsideSource {
            decision: "x".to_owned(),
            root: "x".to_owned(),
        },
        CliError::ReleaseDecisionPathInvalid {
            path: "x".to_owned(),
            detail: "x".to_owned(),
        },
        CliError::ReleasePackageInvalid {
            raw: "x".to_owned(),
            detail: "x".to_owned(),
        },
        CliError::ReleaseOrchestrationRevisionInvalid {
            revision: "x".to_owned(),
            detail: "x".to_owned(),
        },
        CliError::ReleaseArtifactRepositoryInvalid {
            repository: "x".to_owned(),
            detail: "x".to_owned(),
        },
        CliError::ReleaseForgeRepositoryMismatch {
            configured: "x".to_owned(),
            requested: "x".to_owned(),
            from_flag: true,
        },
        CliError::ReleaseOrchestrationFlagsRequired,
        CliError::ReleaseUnexpectedArtifactInputs,
        CliError::ReleaseMissingArtifactInputs,
        CliError::ReleaseReceiptIssue { detail: "x".to_owned() },
        CliError::ReleaseIntentInvalid {
            path: "x".to_owned(),
            detail: "x".to_owned(),
        },
        CliError::ArtifactManifestFileInvalid {
            path: "x".to_owned(),
            detail: "x".to_owned(),
        },
        CliError::ReleaseJsonInvalid {
            path: "x".to_owned(),
            detail: "x".to_owned(),
        },
    ];
    for error in &errors {
        let json = format_error_json("release", false, error);
        let code = json["error"]["code"].as_str().unwrap();
        assert!(
            code.starts_with('E') && code[1..].chars().all(|c| c.is_ascii_digit()),
            "{code}"
        );
        assert!(json["error"]["help"].is_string(), "{code} lacks help");
    }
    let codes: std::collections::BTreeSet<_> = errors
        .iter()
        .map(|e| format_error_json("release", false, e)["error"]["code"].to_string())
        .collect();
    assert_eq!(codes.len(), errors.len(), "release error codes must be unique");
}

/// Every variant that replaced a `CliError::Other(String)` call site carries its own
/// code and help, and the codes are pairwise distinct.
#[test]
fn retired_other_call_sites_now_carry_code_and_help() {
    let errors = [
        CliError::Interactive(inquire::InquireError::IO(std::io::Error::other("x"))),
        CliError::AddInvalidPackageSpec { spec: "x".to_owned() },
        CliError::InvalidSeverity { value: "x".to_owned() },
        CliError::AddNoPackagesInWorkspace,
        CliError::AddNoPackagesSelected,
        CliError::AddSummaryRequired,
        CliError::AddDuplicatePackage {
            package: "x".to_owned(),
        },
        CliError::AddSummaryEmpty,
        CliError::VersionEmitDryRun { flag: "emit-decision" },
        CliError::StrictDiagnosticsPresent {
            messages: vec!["x".to_owned()],
        },
        CliError::PreTagEmpty,
        CliError::PreAlreadyExited,
        CliError::HelpUnknownCommand { name: "x".to_owned() },
        CliError::ReleasePrArgJsonInvalid {
            flag: "snapshot",
            detail: "x".to_owned(),
        },
    ];
    for error in &errors {
        let json = format_error_json("add", false, error);
        let code = json["error"]["code"].as_str().unwrap();
        assert!(
            code.starts_with('E') && code[1..].chars().all(|c| c.is_ascii_digit()),
            "{code}"
        );
        assert!(json["error"]["help"].is_string(), "{code} lacks help");
    }
    let codes: std::collections::BTreeSet<_> = errors
        .iter()
        .map(|e| format_error_json("add", false, e)["error"]["code"].to_string())
        .collect();
    assert_eq!(codes.len(), errors.len(), "retired-Other error codes must be unique");
}
