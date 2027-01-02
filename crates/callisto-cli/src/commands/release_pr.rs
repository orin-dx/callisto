//! Interface for typed managed release-pull-request decisions, and for
//! building the exact forge commit-API file changes the executor submits.
//! `decide` and `verify` are read-only; `commit-plan` reads the Git index
//! and worktree but writes no forge state itself -- the executor script is
//! the only thing that ever calls GitHub.

use std::process::ExitCode;

use callisto_graph::commands::{plan_version, VersionOptions};
use callisto_model::vcs::GitAccess;
use callisto_model::{
    CommitSha, GitHubRepository, ReleasePrActionV2, ReleasePrCommitPlanReport, ReleasePrCommitPlanV1,
    ReleasePrConfigV1, ReleasePrConfigWireV1, ReleasePrDecideReport, ReleasePrDecisionError, ReleasePrDecisionV2,
    ReleasePrDecisionWireV2, ReleasePrSnapshotV2, ReleasePrSnapshotWireV2, ReleasePrVerifyReport,
};

use crate::cli::{
    GlobalArgs, OutputFormat, ReleasePrArgs, ReleasePrCommitPlanArgs, ReleasePrDecideArgs, ReleasePrVerifyArgs,
};
use crate::error::CliError;
use crate::io::{JsonInput, OutputFile, OutputKind};
use crate::output::{emit_line, emit_report};
use crate::runner::CliCommandRunner;
use crate::workspace::load_workspace;

pub fn handle(args: ReleasePrArgs, global: &GlobalArgs) -> Result<ExitCode, CliError> {
    match args {
        ReleasePrArgs::Decide(args) => decide(args, global),
        ReleasePrArgs::Verify(args) => verify(args, global),
        ReleasePrArgs::CommitPlan(args) => commit_plan(args, global),
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReleasePrDecisionInput {
    schema_version: u8,
    config: ReleasePrConfigWireV1,
    snapshot: ReleasePrSnapshotWireV2,
    action: ReleasePrActionV2,
    #[serde(default, deserialize_with = "deserialize_present")]
    command: Option<String>,
    #[serde(default, deserialize_with = "deserialize_present")]
    dry_run: Option<bool>,
}

// Missing report metadata is allowed, but present null values are not.
fn deserialize_present<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::Deserialize<'de>,
{
    T::deserialize(deserializer).map(Some)
}

fn read_decision_arg(origin: JsonInput) -> Result<ReleasePrDecisionWireV2, CliError> {
    let input: ReleasePrDecisionInput = origin.read("decision")?;
    match (&input.command, input.dry_run) {
        (None, None) => {}
        (Some(command), Some(_)) if command == <ReleasePrDecideReport as callisto_model::Report>::COMMAND => {}
        _ => {
            return Err(origin.invalid(
                "decision",
                "report metadata must include command=\"release-pr decide\" and a boolean dryRun".into(),
            ));
        }
    }
    Ok(ReleasePrDecisionWireV2 {
        schema_version: input.schema_version,
        config: input.config,
        snapshot: input.snapshot,
        action: input.action,
    })
}

fn verify(args: ReleasePrVerifyArgs, global: &GlobalArgs) -> Result<ExitCode, CliError> {
    let decision_wire = read_decision_arg(JsonInput::from_arg(&args.decision, global))?;
    let decision = ReleasePrDecisionV2::from_wire(decision_wire)?;
    let snapshot_wire: ReleasePrSnapshotWireV2 = JsonInput::from_arg(&args.snapshot, global).read("snapshot")?;
    let snapshot = ReleasePrSnapshotV2::from_wire(snapshot_wire)?;
    match args.applied_head {
        Some(head) => decision.verify_snapshot_after_update(&snapshot, &CommitSha::parse(&head)?)?,
        None => decision.verify_snapshot(&snapshot)?,
    }
    match global.format {
        OutputFormat::Json => emit_report(&mut crate::output::stdout(), &ReleasePrVerifyReport {}, global.dry_run)?,
        OutputFormat::Text => emit_line("release PR decision still matches forge snapshot")?,
    }
    Ok(ExitCode::SUCCESS)
}

fn decide(args: ReleasePrDecideArgs, global: &GlobalArgs) -> Result<ExitCode, CliError> {
    let snapshot_wire: ReleasePrSnapshotWireV2 = JsonInput::from_arg(&args.snapshot, global).read("snapshot")?;
    let snapshot = ReleasePrSnapshotV2::from_wire(snapshot_wire)?;
    let repository =
        GitHubRepository::parse(&args.repository).map_err(|_error| ReleasePrDecisionError::InvalidRepository {
            repository: args.repository.clone(),
        })?;
    let release_branch = match (args.release_branch, args.default_branch) {
        (Some(release_branch), _) => release_branch,
        (None, Some(default_branch)) => ReleasePrConfigV1::release_branch_for(&args.base_branch, &default_branch)?,
        (None, None) => unreachable!("clap requires --default-branch without --release-branch"),
    };
    let config = ReleasePrConfigV1::new(repository, args.base_branch, release_branch)?;

    let runner = CliCommandRunner;
    let workspace = load_workspace(global, &runner)?;
    let inference = callisto_graph::infer::CommitInference;
    // The plan `version` would apply, so an unparseable changeset fails here instead of looking like nothing pending.
    let options = VersionOptions {
        strict: false,
        allow_empty_changesets: true,
    };
    let plan = plan_version(&workspace, &inference, &options)?;
    let decision = ReleasePrDecisionV2::derive(plan.pending_release().as_ref(), &config, &snapshot)?;

    match global.format {
        OutputFormat::Json => emit_report(
            &mut crate::output::stdout(),
            &ReleasePrDecideReport { decision },
            global.dry_run,
        )?,
        OutputFormat::Text => render_decision(&decision)?,
    }
    Ok(ExitCode::SUCCESS)
}

fn commit_plan(args: ReleasePrCommitPlanArgs, global: &GlobalArgs) -> Result<ExitCode, CliError> {
    let out = args
        .out
        .map(|path| OutputFile::new(global.resolve_file_arg(&path), global.dry_run, OutputKind::CommitPlan))
        .transpose()?;
    let base_commit = CommitSha::parse(&args.base_commit)?;

    let start = dunce::canonicalize(&global.cwd).map_err(|source| CliError::Io {
        source,
        path: Some(global.cwd.clone()),
    })?;
    let runner = CliCommandRunner;
    let git = GitAccess::new(&start, &runner);
    let changes = git.staged_changes_since(&base_commit)?;
    let plan = ReleasePrCommitPlanV1::from_changes(base_commit, args.message, changes)?;

    match out {
        Some(out) => {
            let permit = out.permit();
            out.commit(&permit, &plan)?;
        }
        None => emit_report(
            &mut crate::output::stdout(),
            &ReleasePrCommitPlanReport { plan },
            global.dry_run,
        )?,
    }
    Ok(ExitCode::SUCCESS)
}

fn render_decision(decision: &ReleasePrDecisionV2) -> Result<(), CliError> {
    match &decision.action {
        ReleasePrActionV2::Noop { reason } => emit_line(&format!("release PR: no-op ({reason:?})"))?,
        ReleasePrActionV2::Create { branch, staging_branch } => {
            emit_line(&format!("release PR: create {branch} (staging {staging_branch})"))?
        }
        ReleasePrActionV2::Update {
            pull_request_number,
            branch,
            expected_head_commit,
            staging_branch,
        } => emit_line(&format!(
            "release PR: update #{pull_request_number} ({branch}, expected head {}, staging {staging_branch})",
            expected_head_commit.as_str()
        ))?,
    }
    Ok(())
}

#[cfg(test)]
mod tests;
