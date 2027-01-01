use std::process::ExitCode;

use callisto_model::format::{Changeset, PreState};
use callisto_model::{
    InitReport, MatrixReport, ReleasePendingReport, ReleaseReport, SnapshotReport, StatusReport, VersionReport,
};
use schemars::schema_for;

use crate::cli::{GlobalArgs, SchemaArgs, SchemaReportType};
use crate::error::CliError;
use crate::output::{write_stdout, Envelope};

pub fn handle(args: SchemaArgs, _global: &GlobalArgs) -> Result<ExitCode, CliError> {
    let schema = match args.target_type.unwrap_or_default() {
        SchemaReportType::Status => schema_for!(Envelope<StatusReport>),
        SchemaReportType::Version => schema_for!(Envelope<VersionReport>),
        SchemaReportType::Snapshot => schema_for!(Envelope<SnapshotReport>),
        SchemaReportType::Init => schema_for!(Envelope<InitReport>),
        SchemaReportType::Changeset => schema_for!(Changeset),
        SchemaReportType::PreState => schema_for!(PreState),
        SchemaReportType::Matrix => schema_for!(Envelope<MatrixReport>),
        SchemaReportType::ReleaseReceipt => schema_for!(Envelope<ReleaseReport>),
        SchemaReportType::ReleasePending => schema_for!(Envelope<ReleasePendingReport>),
    };

    // A `schemars::Schema` is a plain JSON tree of strings, numbers, and nested maps;
    // it always serializes.
    let json = serde_json::to_string_pretty(&schema).expect("schema serializes");
    write_stdout(format!("{json}\n").as_bytes())?;
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests;
