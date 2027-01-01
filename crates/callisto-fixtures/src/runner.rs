use std::path::Path;

use callisto_model::{CommandError, CommandOutput, CommandRunner};

/// A runner whose every command succeeds and prints nothing, for code that must not depend on what a program says.
#[derive(Debug, Clone, Copy)]
pub struct NoopRunner;

impl CommandRunner for NoopRunner {
    fn run(&self, _program: &str, _args: &[&str], _cwd: &Path) -> Result<CommandOutput, CommandError> {
        Ok(CommandOutput {
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        })
    }

    fn run_with_stdin(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        _stdin: &[u8],
    ) -> Result<CommandOutput, CommandError> {
        self.run(program, args, cwd)
    }
}
