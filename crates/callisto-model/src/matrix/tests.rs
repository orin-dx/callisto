use super::*;

/// An empty MatrixReport with no diagnostics
/// serializes to exactly {"schemaVersion":1,"platformTargets":{}}
/// with no "diagnostics" key present.
#[test]
fn empty_matrix_report_serializes_with_no_diagnostics_key() {
    let report = MatrixReport {
        schema_version: 1,
        platform_targets: std::collections::BTreeMap::new(),
        diagnostics: Vec::new(),
    };
    let json = serde_json::to_value(&report).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "schemaVersion": 1,
            "platformTargets": {}
        })
    );
}

/// PlatformTargetKind has exactly two variants (napi, maturin) --
/// deserializing a "dotnet-aot" kind must fail.
#[test]
fn platform_target_kind_rejects_unknown_dotnet_aot_variant() {
    let raw = serde_json::json!({
        "kind": "dotnet-aot",
        "targets": []
    });
    let result: Result<PlatformTargetGroup, _> = serde_json::from_value(raw);
    assert!(result.is_err(), "expected deserialization of kind=dotnet-aot to fail");
}
