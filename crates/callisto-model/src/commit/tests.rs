use super::*;

/// Spec: the trait is object-safe. Consumers take `&dyn CommitWalker`
/// so that a single non-generic function body serves every backend.
#[test]
fn test_commit_walker_is_object_safe() {
    struct Empty;
    impl CommitWalker for Empty {
        fn commits_since(
            &self,
            _since_ref: Option<&str>,
            _path_sets: &[&[PathBuf]],
        ) -> Result<Vec<Vec<CommitRecord>>, CommitWalkError> {
            Ok(Vec::new())
        }
    }

    let walker: &dyn CommitWalker = &Empty;
    assert!(walker.commits_since(None, &[&[]]).unwrap().is_empty());
}

/// Spec: a `CommandError` converts into `CommitWalkError` transparently,
/// so a shelled-out backend can propagate spawn failures with `?`.
#[test]
fn test_command_error_converts_transparently() {
    let err: CommitWalkError = CommandError::NotFound {
        program: "git".to_string(),
    }
    .into();

    assert!(matches!(err, CommitWalkError::Command(_)));
    assert_eq!(
        err.to_string(),
        "`git` was not found; callisto requires it to be available"
    );
}
