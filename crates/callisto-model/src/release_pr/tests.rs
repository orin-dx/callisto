use super::*;

fn sha() -> CommitSha {
    CommitSha::parse("0123456789abcdef0123456789abcdef01234567").unwrap()
}

fn other_sha() -> CommitSha {
    CommitSha::parse("fedcba9876543210fedcba9876543210fedcba98").unwrap()
}

fn repository() -> GitHubRepository {
    GitHubRepository::parse("orin-dx/callisto").unwrap()
}

fn pending() -> PendingRelease {
    PendingRelease::new([(
        crate::PackageId::parse("cargo/pkg").unwrap(),
        crate::Version::semver(1, 0, 1),
    )])
    .unwrap()
}

#[test]
fn pending_release_is_never_empty_and_keeps_its_packages() {
    assert_eq!(PendingRelease::new([]), None);
    let id = crate::PackageId::parse("cargo/pkg").unwrap();
    let pending = pending();
    assert_eq!(
        pending.packages().collect::<Vec<_>>(),
        vec![(&id, &crate::Version::semver(1, 0, 1))]
    );
}

fn config() -> ReleasePrConfigV1 {
    ReleasePrConfigV1::new(
        repository(),
        "main".to_string(),
        "callisto/version-packages".to_string(),
    )
    .unwrap()
}

fn snapshot(prs: Vec<ReleasePrPullRequestV2>) -> ReleasePrSnapshotV2 {
    ReleasePrSnapshotV2::new(repository(), "main".to_string(), sha(), prs).unwrap()
}

fn pr(number: u64, branch: &str) -> ReleasePrPullRequestV2 {
    ReleasePrPullRequestV2 {
        number,
        head_repository: repository(),
        head_branch: branch.to_string(),
        head_commit: other_sha(),
    }
}

#[test]
fn derives_create_when_no_managed_pr_exists() {
    let decision = ReleasePrDecisionV2::derive(Some(&pending()), &config(), &snapshot(vec![])).unwrap();
    assert_eq!(
        decision.action,
        ReleasePrActionV2::Create {
            branch: "callisto/version-packages".to_string(),
            staging_branch: "callisto/version-packages--staging".to_string(),
        }
    );
    assert_eq!(decision.config, config());
}

#[test]
fn derives_update_with_staging_branch_and_expected_head_for_canonical_or_replacement_pr() {
    for branch in [
        "callisto/version-packages",
        "callisto/version-packages--0123456789abcdef0123456789abcdef01234567",
    ] {
        let decision =
            ReleasePrDecisionV2::derive(Some(&pending()), &config(), &snapshot(vec![pr(42, branch)])).unwrap();
        assert_eq!(
            decision.action,
            ReleasePrActionV2::Update {
                pull_request_number: 42,
                branch: branch.to_string(),
                expected_head_commit: other_sha(),
                staging_branch: "callisto/version-packages--staging".to_string(),
            }
        );
    }
}

#[test]
fn derive_rejects_pull_request_on_staging_branch() {
    let staging_pr = pr(7, "callisto/version-packages--staging");
    assert!(matches!(
        ReleasePrDecisionV2::derive(Some(&pending()), &config(), &snapshot(vec![staging_pr])),
        Err(ReleasePrDecisionError::StagingBranchPullRequest { number: 7 })
    ));
}

#[test]
fn action_v2_fields_serialize_as_camel_case() {
    let update = ReleasePrActionV2::Update {
        pull_request_number: 42,
        branch: "callisto/version-packages".to_string(),
        expected_head_commit: other_sha(),
        staging_branch: "callisto/version-packages--staging".to_string(),
    };
    let value = serde_json::to_value(&update).unwrap();
    assert_eq!(value["kind"], "update");
    assert_eq!(value["pullRequestNumber"], 42);
    assert_eq!(value["expectedHeadCommit"], other_sha().as_str());
    assert_eq!(value["stagingBranch"], "callisto/version-packages--staging");
    assert!(value.get("pull_request_number").is_none());

    let create = ReleasePrActionV2::Create {
        branch: "callisto/version-packages".to_string(),
        staging_branch: "callisto/version-packages--staging".to_string(),
    };
    let value = serde_json::to_value(&create).unwrap();
    assert_eq!(value["kind"], "create");
    assert_eq!(value["stagingBranch"], "callisto/version-packages--staging");
}

#[test]
fn no_pending_changesets_is_noop_after_snapshot_validation() {
    let decision =
        ReleasePrDecisionV2::derive(None, &config(), &snapshot(vec![pr(42, "callisto/version-packages")])).unwrap();
    assert_eq!(
        decision.action,
        ReleasePrActionV2::Noop {
            reason: ReleasePrNoopReasonV1::NoPendingChangesets
        }
    );
}

#[test]
fn rejects_ambiguous_foreign_and_malformed_managed_prs() {
    let ambiguous = snapshot(vec![
        pr(1, "callisto/version-packages"),
        pr(2, "callisto/version-packages--0123456789abcdef0123456789abcdef01234567"),
    ]);
    assert!(matches!(
        ReleasePrDecisionV2::derive(Some(&pending()), &config(), &ambiguous),
        Err(ReleasePrDecisionError::AmbiguousManagedPullRequests { .. })
    ));

    let mut foreign = pr(1, "callisto/version-packages");
    foreign.head_repository = GitHubRepository::parse("fork/callisto").unwrap();
    assert!(matches!(
        ReleasePrDecisionV2::derive(Some(&pending()), &config(), &snapshot(vec![foreign])),
        Err(ReleasePrDecisionError::ForeignManagedPullRequest { .. })
    ));

    assert!(matches!(
        ReleasePrDecisionV2::derive(
            Some(&pending()),
            &config(),
            &snapshot(vec![pr(1, "callisto/version-packages--bad")])
        ),
        Err(ReleasePrDecisionError::MalformedManagedBranch { .. })
    ));
}

#[test]
fn deserialization_rejects_unknown_fields_and_schema_mismatch() {
    let unknown = r#"{"schemaVersion":1,"repository":"orin-dx/callisto","baseBranch":"main","releaseBranch":"callisto/version-packages","unexpected":true}"#;
    assert!(serde_json::from_str::<ReleasePrConfigV1>(unknown).is_err());
    let version = r#"{"schemaVersion":2,"repository":"orin-dx/callisto","baseBranch":"main","releaseBranch":"callisto/version-packages"}"#;
    assert!(serde_json::from_str::<ReleasePrConfigV1>(version).is_err());
}

#[test]
fn snapshot_v2_rejects_v1_wire_and_unknown_fields() {
    // The v1 shape lacked `headCommit` and had `workflowDeltaFromBase` instead.
    let v1_shaped = r#"{"schemaVersion":2,"repository":"orin-dx/callisto","baseBranch":"main","baseCommit":"0123456789abcdef0123456789abcdef01234567","openPullRequests":[{"number":1,"headRepository":"orin-dx/callisto","headBranch":"callisto/version-packages","workflowDeltaFromBase":false}]}"#;
    assert!(serde_json::from_str::<ReleasePrSnapshotV2>(v1_shaped).is_err());

    let wrong_version = r#"{"schemaVersion":1,"repository":"orin-dx/callisto","baseBranch":"main","baseCommit":"0123456789abcdef0123456789abcdef01234567","openPullRequests":[]}"#;
    assert!(serde_json::from_str::<ReleasePrSnapshotV2>(wrong_version).is_err());
}

/// A duplicate pull request number in a snapshot deserialized via the wire type then
/// validated with `from_wire` must surface as the typed `DuplicatePullRequestNumber`
/// (`E143`), not a generic `serde` string -- unlike deserializing straight into
/// `ReleasePrSnapshotV2`, which loses the code (see `snapshot_v2_rejects_v1_wire_and_unknown_fields`
/// for that generic path, kept for other callers).
#[test]
fn snapshot_from_wire_preserves_duplicate_pull_request_number_code() {
    let raw = r#"{"schemaVersion":2,"repository":"orin-dx/callisto","baseBranch":"main","baseCommit":"0123456789abcdef0123456789abcdef01234567","openPullRequests":[{"number":1,"headRepository":"orin-dx/callisto","headBranch":"a","headCommit":"0123456789abcdef0123456789abcdef01234567"},{"number":1,"headRepository":"orin-dx/callisto","headBranch":"b","headCommit":"0123456789abcdef0123456789abcdef01234567"}]}"#;
    let wire: ReleasePrSnapshotWireV2 = serde_json::from_str(raw).unwrap();
    assert!(matches!(
        ReleasePrSnapshotV2::from_wire(wire),
        Err(ReleasePrDecisionError::DuplicatePullRequestNumber)
    ));
}

/// An unsafe branch name in a config deserialized via the wire type then validated with
/// `from_wire` must surface as the typed `InvalidBranch` (`E142`), not a generic `serde`
/// string.
#[test]
fn config_from_wire_preserves_invalid_branch_code() {
    let raw = r#"{"schemaVersion":1,"repository":"orin-dx/callisto","baseBranch":"ma..in","releaseBranch":"callisto/version-packages"}"#;
    let wire: ReleasePrConfigWireV1 = serde_json::from_str(raw).unwrap();
    assert!(matches!(
        ReleasePrConfigV1::from_wire(wire),
        Err(ReleasePrDecisionError::InvalidBranch {
            kind: "base branch",
            ..
        })
    ));
}

/// A decision's nested config and snapshot are validated (not merely structurally
/// deserialized) by `ReleasePrDecisionV2::from_wire`, so a duplicate pull request number
/// nested inside a decision still surfaces its typed `E143`.
#[test]
fn decision_from_wire_validates_nested_snapshot() {
    let raw = format!(
        r#"{{"schemaVersion":2,"config":{{"schemaVersion":1,"repository":"orin-dx/callisto","baseBranch":"main","releaseBranch":"callisto/version-packages"}},"snapshot":{{"schemaVersion":2,"repository":"orin-dx/callisto","baseBranch":"main","baseCommit":"{sha}","openPullRequests":[{{"number":1,"headRepository":"orin-dx/callisto","headBranch":"a","headCommit":"{sha}"}},{{"number":1,"headRepository":"orin-dx/callisto","headBranch":"b","headCommit":"{sha}"}}]}},"action":{{"kind":"noop","reason":{{"kind":"noPendingChangesets"}}}}}}"#,
        sha = "0123456789abcdef0123456789abcdef01234567"
    );
    let wire: ReleasePrDecisionWireV2 = serde_json::from_str(&raw).unwrap();
    assert!(matches!(
        ReleasePrDecisionV2::from_wire(wire),
        Err(ReleasePrDecisionError::DuplicatePullRequestNumber)
    ));
}

#[test]
fn from_wire_reports_unsupported_schema_version() {
    let wire = ReleasePrConfigWireV1 {
        schema_version: 99,
        repository: repository(),
        base_branch: "main".to_string(),
        release_branch: "callisto/version-packages".to_string(),
    };
    assert!(matches!(
        ReleasePrConfigV1::from_wire(wire),
        Err(ReleasePrDecisionError::UnsupportedSchemaVersion {
            found: 99,
            expected: 1,
            ..
        })
    ));
}

#[test]
fn snapshot_recheck_is_order_independent_but_rejects_a_moved_head_or_race() {
    let decision = ReleasePrDecisionV2::derive(
        Some(&pending()),
        &config(),
        &snapshot(vec![pr(42, "callisto/version-packages")]),
    )
    .unwrap();
    let same = snapshot(vec![pr(42, "callisto/version-packages")]);
    assert!(decision.verify_snapshot(&same).is_ok());

    let mut moved_head = pr(42, "callisto/version-packages");
    moved_head.head_commit = sha();
    let moved = snapshot(vec![moved_head]);
    assert!(matches!(
        decision.verify_snapshot(&moved),
        Err(ReleasePrDecisionError::SnapshotChanged)
    ));

    let changed = snapshot(vec![pr(43, "callisto/version-packages")]);
    assert!(matches!(
        decision.verify_snapshot(&changed),
        Err(ReleasePrDecisionError::SnapshotChanged)
    ));
}

#[test]
fn snapshot_after_update_accepts_only_the_applied_head_transition() {
    let original = snapshot(vec![pr(42, "callisto/version-packages"), pr(99, "other-work")]);
    let decision = ReleasePrDecisionV2::derive(Some(&pending()), &config(), &original).unwrap();
    let mut applied = original.clone();
    applied.open_pull_requests[0].head_commit = sha();
    assert!(decision.verify_snapshot_after_update(&applied, &sha()).is_ok());
    assert!(decision.verify_snapshot_after_update(&original, &sha()).is_err());
    assert!(decision.verify_snapshot(&applied).is_err());
    assert!(decision.verify_snapshot_after_update(&original, &other_sha()).is_err());
    assert!(decision.verify_snapshot_after_update(&applied, &other_sha()).is_err());

    let mut unrelated_head = applied.clone();
    unrelated_head.open_pull_requests[1].head_commit = sha();
    let mut changed_base = applied.clone();
    changed_base.base_commit = other_sha();
    let mut changed_branch = applied.clone();
    changed_branch.open_pull_requests[0].head_branch = "other-branch".into();
    let mut changed_repository = applied.clone();
    changed_repository.repository = GitHubRepository::parse("other/callisto").unwrap();
    let mut closed_pr = applied.clone();
    closed_pr.open_pull_requests.remove(0);
    let mut added_pr = applied.clone();
    added_pr.open_pull_requests.push(pr(100, "other-work"));
    for observed in [
        unrelated_head,
        changed_base,
        changed_branch,
        changed_repository,
        closed_pr,
        added_pr,
    ] {
        assert!(matches!(
            decision.verify_snapshot_after_update(&observed, &sha()),
            Err(ReleasePrDecisionError::SnapshotChanged)
        ));
    }
}

#[test]
fn snapshot_after_update_rejects_nonupdate_and_inconsistent_decisions() {
    for pending in [None, Some(pending())] {
        let original = snapshot(vec![]);
        let decision = ReleasePrDecisionV2::derive(pending.as_ref(), &config(), &original).unwrap();
        assert!(decision.verify_snapshot_after_update(&original, &sha()).is_err());
    }
    let original = snapshot(vec![pr(42, "callisto/version-packages")]);
    let mut decision = ReleasePrDecisionV2::derive(Some(&pending()), &config(), &original).unwrap();
    if let ReleasePrActionV2::Update {
        pull_request_number, ..
    } = &mut decision.action
    {
        *pull_request_number = 43;
    }
    assert!(decision.verify_snapshot_after_update(&original, &sha()).is_err());
}

fn added(path: &str, contents: &[u8]) -> StagedChangeV1 {
    StagedChangeV1 {
        path: path.to_string(),
        kind: StagedChangeKindV1::Added,
        new_mode: Some(REGULAR_FILE_MODE),
        contents: Some(contents.to_vec()),
    }
}

fn deleted(path: &str) -> StagedChangeV1 {
    StagedChangeV1 {
        path: path.to_string(),
        kind: StagedChangeKindV1::Deleted,
        new_mode: None,
        contents: None,
    }
}

#[test]
fn commit_plan_rejects_empty_change_set() {
    assert!(matches!(
        ReleasePrCommitPlanV1::from_changes(sha(), "msg".to_string(), vec![]),
        Err(ReleasePrDecisionError::EmptyCommitPlan { .. })
    ));
}

#[test]
fn commit_plan_rejects_non_regular_modes() {
    let executable = StagedChangeV1 {
        path: "script.sh".to_string(),
        kind: StagedChangeKindV1::Added,
        new_mode: Some(0o100755),
        contents: Some(b"echo hi".to_vec()),
    };
    assert!(matches!(
        ReleasePrCommitPlanV1::from_changes(sha(), "msg".to_string(), vec![executable]),
        Err(ReleasePrDecisionError::UnsupportedFileMode { mode: 0o100755, .. })
    ));

    let symlink = StagedChangeV1 {
        path: "link".to_string(),
        kind: StagedChangeKindV1::Added,
        new_mode: Some(0o120000),
        contents: Some(b"target".to_vec()),
    };
    assert!(matches!(
        ReleasePrCommitPlanV1::from_changes(sha(), "msg".to_string(), vec![symlink]),
        Err(ReleasePrDecisionError::UnsupportedFileMode { mode: 0o120000, .. })
    ));
}

#[test]
fn commit_plan_rejects_rename_copy_type_change_and_unmerged() {
    for kind in [
        StagedChangeKindV1::Renamed,
        StagedChangeKindV1::Copied,
        StagedChangeKindV1::TypeChanged,
        StagedChangeKindV1::Unmerged,
    ] {
        let change = StagedChangeV1 {
            path: "x".to_string(),
            kind,
            new_mode: Some(REGULAR_FILE_MODE),
            contents: Some(vec![]),
        };
        assert!(matches!(
            ReleasePrCommitPlanV1::from_changes(sha(), "msg".to_string(), vec![change]),
            Err(ReleasePrDecisionError::UnsupportedChangeKind { .. })
        ));
    }
}

#[test]
fn commit_plan_rejects_workflow_and_unsafe_paths() {
    for path in [
        ".github/workflows/ci.yml",
        ".github/workflows",
        "../escape.txt",
        "a/../../escape.txt",
        "/absolute.txt",
        ".git/config",
    ] {
        assert!(
            matches!(
                ReleasePrCommitPlanV1::from_changes(sha(), "msg".to_string(), vec![added(path, b"x")]),
                Err(ReleasePrDecisionError::ForbiddenCommitPlanPath { .. })
            ),
            "expected {path} to be forbidden"
        );
    }
}

#[test]
fn commit_plan_rejects_oversized_payload() {
    let huge = vec![0u8; MAX_COMMIT_PLAN_BYTES + 1];
    assert!(matches!(
        ReleasePrCommitPlanV1::from_changes(sha(), "msg".to_string(), vec![added("big.bin", &huge)]),
        Err(ReleasePrDecisionError::CommitPlanTooLarge { .. })
    ));
}

#[test]
fn commit_plan_base64_round_trips_crlf_and_binary_bytes() {
    let crlf = b"line one\r\nline two\r\n".to_vec();
    let binary: Vec<u8> = (0..=255u8).collect();
    let plan = ReleasePrCommitPlanV1::from_changes(
        sha(),
        "msg".to_string(),
        vec![
            added("crlf.txt", &crlf),
            added("binary.bin", &binary),
            deleted("old.md"),
        ],
    )
    .unwrap();
    assert_eq!(plan.additions.len(), 2);
    assert_eq!(
        plan.deletions,
        vec![ReleasePrFileDeletionV1 {
            path: "old.md".to_string()
        }]
    );
    let crlf_entry = plan.additions.iter().find(|a| a.path == "crlf.txt").unwrap();
    assert_eq!(BASE64.decode(&crlf_entry.contents_base64).unwrap(), crlf);
    let binary_entry = plan.additions.iter().find(|a| a.path == "binary.bin").unwrap();
    assert_eq!(BASE64.decode(&binary_entry.contents_base64).unwrap(), binary);
    assert_eq!(plan.total_content_bytes, crlf.len() + binary.len());
}

#[test]
fn commit_plan_serializes_camel_case_and_schema_version() {
    let plan = ReleasePrCommitPlanV1::from_changes(
        sha(),
        "chore(release): version packages".to_string(),
        vec![added("VERSION", b"1.2.3")],
    )
    .unwrap();
    let value = serde_json::to_value(&plan).unwrap();
    assert_eq!(value["schemaVersion"], 1);
    assert_eq!(value["baseCommit"], sha().as_str());
    assert_eq!(value["additions"][0]["path"], "VERSION");
    assert!(value["additions"][0].get("contentsBase64").is_some());
    assert!(value.get("total_content_bytes").is_none());

    let round_tripped: ReleasePrCommitPlanV1 = serde_json::from_value(value).unwrap();
    assert_eq!(round_tripped, plan);
}

#[test]
fn another_bases_release_branch_is_not_managed_by_the_default_bases_run() {
    let other = ReleasePrConfigV1::release_branch_for("release/1.0", "main").unwrap();
    let decision = ReleasePrDecisionV2::derive(Some(&pending()), &config(), &snapshot(vec![pr(7, &other)])).unwrap();
    assert!(matches!(decision.action, ReleasePrActionV2::Create { .. }));
}
