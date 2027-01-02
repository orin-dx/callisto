#![cfg_attr(not(test), deny(clippy::unwrap_used))]
#![allow(clippy::result_large_err)]
#![deny(clippy::print_stdout, clippy::print_stderr)]

use std::io::Write as _;
use std::process::ExitCode;

use clap::error::ErrorKind;
use clap::Parser;

use callisto_cli::cli::{Cli, Command};
use callisto_cli::commands::*;
use callisto_cli::output::advise;
use callisto_graph::ExitKind;

// Exit codes: 0 success, 1 failure, 2 usage error: from clap, or a handler error whose `exit_kind` is usage, 130 cancelled at a prompt with nothing written (docs/stability.md). A handler's `Ok(code)` is returned as is.

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        // Help and version are output, so they go through the shared stdout sink like every report.
        Err(shown) if matches!(shown.kind(), ErrorKind::DisplayHelp | ErrorKind::DisplayVersion) => {
            return match write!(callisto_cli::color::stdout(), "{}", shown.render().ansi()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(source) => {
                    let error = callisto_cli::error::CliError::from(source);
                    let text = callisto_cli::error::format_error_text(&error);
                    advise(&mut std::io::stderr(), callisto_cli::color::for_stderr(&text));
                    ExitCode::FAILURE
                }
            };
        }
        Err(usage) => usage.exit(),
    };
    let command_name = cli.command.report_name();

    let res = match cli.command {
        Command::Add(args) => add::handle(args, &cli.global),
        Command::Status(args) => status::handle(args, &cli.global),
        Command::Matrix(args) => matrix::handle(args, &cli.global),
        Command::Version(args) => version::handle(args, &cli.global),
        Command::Pre(args) => pre::handle(args, &cli.global),
        Command::Snapshot(args) => snapshot::handle(args, &cli.global),
        Command::Init(args) => init::handle(args, &cli.global),
        Command::ComposePrBody(args) => compose_pr_body::handle(args, &cli.global),
        Command::Release(args) => release::handle(args, &cli.global),
        Command::ReleasePr(args) => release_pr::handle(args, &cli.global),
        Command::Completions(args) => completions::handle(args, &cli.global),
        Command::Schema(args) => schema::handle(args, &cli.global),
    };

    match res {
        Ok(code) => code,
        Err(err) => {
            let exit = if matches!(err, callisto_cli::error::CliError::Cancelled) {
                ExitCode::from(callisto_cli::tty::CANCELLED_EXIT)
            } else {
                match err.exit_kind() {
                    ExitKind::Usage => ExitCode::from(2),
                    ExitKind::Runtime => ExitCode::FAILURE,
                }
            };
            // The exit status is decided; the error card is best effort.
            let stderr = &mut std::io::stderr();
            if cli.global.format == callisto_cli::cli::OutputFormat::Json {
                let report = callisto_cli::error::format_error_json(command_name, cli.global.dry_run, &err);
                let terminal = std::io::IsTerminal::is_terminal(&std::io::stderr());
                let text = callisto_cli::output::json_text(&report, terminal);
                advise(stderr, format_args!("{text}\n"));
            } else {
                let indeterminate = matches!(
                    miette::Diagnostic::code(&err).map(|code| code.to_string()).as_deref(),
                    Some("E157" | "E176")
                );
                let text = callisto_cli::error::format_error_text(&err);
                advise(stderr, callisto_cli::color::for_stderr(&text));
                if let Some(summary) = indeterminate.then(callisto_cli::runner::last_failed_command).flatten() {
                    advise(
                        stderr,
                        format_args!("Most recent failed command (redacted):\n{summary}\n"),
                    );
                }
            }
            exit
        }
    }
}
