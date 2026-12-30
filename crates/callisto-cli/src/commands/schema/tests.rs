use super::*;

fn global() -> GlobalArgs {
    GlobalArgs {
        format: crate::cli::OutputFormat::Text,
        cwd: std::path::PathBuf::from("."),
        dry_run: false,
    }
}

/// Every registry entry actually produces a schema; an unknown `--type`
/// value is rejected earlier, at clap parse time (see `cli.rs`'s
/// `schema_type_rejects_unknown_value_as_a_usage_error`), so this
/// handler-level test only needs to cover the exhaustive match's arms.
#[test]
fn handle_succeeds_for_every_registered_type() {
    for target_type in [
        SchemaReportType::Status,
        SchemaReportType::Version,
        SchemaReportType::Snapshot,
        SchemaReportType::Init,
        SchemaReportType::Changeset,
        SchemaReportType::PreState,
        SchemaReportType::Matrix,
        SchemaReportType::ReleaseReceipt,
        SchemaReportType::ReleasePending,
    ] {
        let result = handle(
            SchemaArgs {
                target_type: Some(target_type),
            },
            &global(),
        );
        assert!(result.is_ok(), "target_type={target_type:?}");
    }
}
