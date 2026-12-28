use std::path::PathBuf;

#[derive(Clone, Debug, thiserror::Error, miette::Diagnostic, PartialEq, Eq)]
#[non_exhaustive]
pub enum ChangelogError {
    #[error("changelog rendering requires at least one entry, but received empty input")]
    #[diagnostic(
        code(E060),
        help("Include at least one changelog entry before rendering a changelog section.")
    )]
    EmptyInput,

    #[error("cannot render changelog entry with Severity::None")]
    #[diagnostic(
        code(E061),
        help("Changesets with severity `none` do not produce changelog entries; omit them when rendering.")
    )]
    SeverityNoneEntry,

    #[error("failed to read changelog at `{path}`: {message}")]
    #[diagnostic(
        code(E062),
        help("Check that `{}` exists and is readable UTF-8 text.", path.display())
    )]
    ReadFailed { path: PathBuf, message: String },

    #[error("failed to write changelog at `{path}`: {message}")]
    #[diagnostic(
        code(E063),
        help("Check write permissions and available disk space for `{}`.", path.display())
    )]
    WriteFailed { path: PathBuf, message: String },
}
