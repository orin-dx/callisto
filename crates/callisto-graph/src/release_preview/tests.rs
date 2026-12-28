use super::*;
use callisto_model::Version;

fn bump(severity: Severity) -> PlannedBump {
    PlannedBump {
        package: PackageId::parse("core-crate").unwrap(),
        from: Version::semver(1, 0, 0),
        to: Version::semver(1, 0, 1),
        severity,
        governed_by: None,
        trigger: None,
        writes: vec![],
    }
}

#[test]
fn a_bare_package_takes_its_ecosystem_from_its_manifest() {
    let with_write = |path: &str| PlannedBump {
        writes: vec![VersionWriteTarget::Manifest(path.into())],
        ..bump(Severity::Patch)
    };
    assert_eq!(
        bump_ecosystem(&with_write("crates/a/Cargo.toml")),
        Some(Ecosystem::Cargo)
    );
    assert_eq!(bump_ecosystem(&with_write("web/package.json")), Some(Ecosystem::Npm));
    assert_eq!(bump_ecosystem(&with_write("py/pyproject.toml")), Some(Ecosystem::Pypi));
    assert_eq!(bump_ecosystem(&bump(Severity::Patch)), None);
}

fn operations_for(
    distributions: &[(callisto_model::Ecosystem, &str, Version, &str)],
) -> Vec<callisto_model::ReleaseOperationId> {
    use callisto_model::{RegistryBindingDigest, RegistryBindingId, ReleaseOperationId, ReleasePackageId};
    let digest = RegistryBindingDigest::parse(&"0".repeat(64)).unwrap();
    let mut ids = Vec::new();
    for (ecosystem, name, version, registry) in distributions {
        let package = ReleasePackageId::new(*ecosystem, name).unwrap();
        let binding = RegistryBindingId::new(*registry, digest.clone()).unwrap();
        ids.push(ReleaseOperationId::registry_publish(
            package.clone(),
            version.clone(),
            binding,
        ));
        ids.push(ReleaseOperationId::tag(package, version.clone()));
    }
    ids
}

#[test]
fn two_distributions_with_one_name_stay_two_rows_with_their_own_version_and_registry() {
    use callisto_model::Ecosystem;
    let ids = operations_for(&[
        (Ecosystem::Cargo, "shared", Version::semver(1, 0, 0), "crates-io"),
        (Ecosystem::Npm, "shared", Version::semver(2, 0, 0), "npm"),
        (Ecosystem::Cargo, "only-cargo", Version::semver(3, 0, 0), "crates-io"),
    ]);

    let rows = group_operations(&ids);

    let summary: Vec<(&str, &str, &[String])> = rows
        .iter()
        .map(|row| (row.package.as_str(), row.version.as_str(), row.registries.as_slice()))
        .collect();
    assert_eq!(
        summary,
        [
            ("cargo/shared", "1.0.0", &["crates.io".to_owned()][..]),
            ("npm/shared", "2.0.0", &["npm".to_owned()][..]),
            ("only-cargo", "3.0.0", &["crates.io".to_owned()][..]),
        ]
    );
}

#[test]
fn a_package_that_cannot_be_named_leaves_the_release_unselected() {
    let mut plan_bump = bump(Severity::Patch);
    plan_bump.writes = vec![];
    let plan = VersionPlan {
        bumps: vec![plan_bump],
        rewrites: vec![],
        platform_writes: vec![],
        optional_dep_updates: vec![],
        changelog_writes: vec![],
        consumed_changesets: vec![],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        pre_state_update: None,
        pre_json_path: std::path::PathBuf::new(),
        pre_json_original_text: None,
        delete_pre_json: None,
        diagnostics: vec![],
    };
    // No manifest write, so no ecosystem: the preview must not claim a selection it cannot name.
    let preview = build_release_preview(&plan);
    assert!(preview.packages.iter().all(|package| package.release_id.is_none()));
    assert!(preview.packages.iter().all(|package| package.ecosystem == "unknown"));
}

fn plan_with_summary(severity: Severity, from: Version, summary: &str) -> VersionPlan {
    let mut planned = bump(severity);
    planned.from = from;
    let package = planned.package.clone();
    VersionPlan {
        bumps: vec![planned],
        rewrites: vec![],
        platform_writes: vec![],
        optional_dep_updates: vec![],
        changelog_writes: vec![crate::plan::ChangelogWrite {
            changelog_path: std::path::PathBuf::from("CHANGELOG.md"),
            input: crate::changelog::ChangelogInput {
                package,
                to: Some(Version::semver(2, 0, 0)),
                entries: vec![crate::changelog::ChangelogEntry {
                    severity,
                    source: crate::changelog::ChangeSource::Changeset {
                        filename: "x.md".to_owned(),
                        summary: summary.to_owned(),
                    },
                }],
                style: Default::default(),
            },
        }],
        consumed_changesets: vec![],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        pre_state_update: None,
        pre_json_path: std::path::PathBuf::new(),
        pre_json_original_text: None,
        delete_pre_json: None,
        diagnostics: vec![],
    }
}

fn ids(preview: &ReleasePreview) -> Vec<FindingId> {
    preview.findings.iter().map(|finding| finding.id).collect()
}

fn applied(preview: &ReleasePreview) -> Vec<String> {
    preview
        .pr_labels()
        .into_iter()
        .filter(|label| label.applied)
        .map(|label| label.name)
        .collect()
}

#[test]
fn a_clean_release_is_ready_with_its_bump_label() {
    let plan = plan_with_summary(Severity::Minor, Version::semver(1, 0, 0), "Add a flag.");
    assert_eq!(
        applied(&build_release_preview(&plan)),
        ["callisto: ready", "bump: minor"]
    );
}

#[test]
fn a_breaking_marker_and_an_action_marker_label_the_release_and_it_is_not_ready() {
    let plan = plan_with_summary(
        Severity::Minor,
        Version::semver(0, 4, 0),
        "Drops a flag.\n\nBreaking: `--old` is gone.\n\nAction: switch to `--new`.",
    );
    assert_eq!(
        applied(&build_release_preview(&plan)),
        ["callisto: breaking", "callisto: action-required", "bump: minor"]
    );
}

#[test]
fn a_major_bump_is_breaking_and_a_refused_plan_is_blocked() {
    let plan = plan_with_summary(Severity::Major, Version::semver(1, 0, 0), "Rewrite.");
    let preview = build_release_preview(&plan).with_publish(PublishOutlook::Blocked {
        code: Some("E320".to_owned()),
        message: "no".to_owned(),
    });
    assert_eq!(
        applied(&preview),
        ["callisto: blocked", "callisto: breaking", "bump: major"]
    );
}

#[test]
fn unreleased_changes_label_the_release_and_the_whole_catalog_is_always_listed() {
    let plan = plan_with_summary(Severity::Patch, Version::semver(1, 0, 0), "Fix.");
    let preview = build_release_preview(&plan).with_unreleased(vec![UnreleasedChange {
        package: "other".to_owned(),
        files: 1,
    }]);
    assert_eq!(applied(&preview), ["callisto: unreleased-changes", "bump: patch"]);
    // Every label is present with its flag, so a caller can remove the ones that stopped applying.
    let names: Vec<String> = preview.pr_labels().into_iter().map(|label| label.name).collect();
    assert_eq!(names.len(), 8);
    assert!(names.contains(&"callisto: ready".to_owned()));
}

#[test]
fn a_breaking_marker_replaces_the_compatibility_claim_and_names_the_packages() {
    let plan = plan_with_summary(
        Severity::Minor,
        Version::semver(0, 4, 0),
        "Drops a flag.\n\nBreaking: `--old` is gone.\n\nAction: switch to `--new`.",
    );

    let preview = build_release_preview(&plan);

    let markers: Vec<&Finding> = preview
        .findings
        .iter()
        .filter(|finding| finding.id == FindingId::BreakingMarker || finding.id == FindingId::ActionRequired)
        .collect();
    assert_eq!(markers.len(), 2);
    assert_eq!(markers[0].id, FindingId::BreakingMarker);
    assert_eq!(markers[0].message, "`--old` is gone.");
    assert_eq!(markers[0].packages, ["core-crate"]);
    assert!(markers.iter().all(|finding| finding.level == FindingLevel::Pause));
    assert!(!ids(&preview).contains(&FindingId::Compatible));
}

#[test]
fn a_breaking_marker_on_too_low_a_bump_is_flagged() {
    for (severity, from, flagged) in [
        (Severity::Patch, Version::semver(1, 0, 0), true),
        (Severity::Minor, Version::semver(1, 0, 0), true),
        (Severity::Major, Version::semver(1, 0, 0), false),
        (Severity::Minor, Version::semver(0, 4, 0), false),
        (Severity::Patch, Version::semver(0, 4, 0), true),
        (Severity::Major, Version::semver(0, 4, 0), false),
    ] {
        let plan = plan_with_summary(severity, from.clone(), "Drops it.\n\nBreaking: `--old` is gone.");
        let preview = build_release_preview(&plan);
        assert_eq!(
            ids(&preview).contains(&FindingId::BreakingBumpMismatch),
            flagged,
            "{severity:?} from {}",
            from.render()
        );
    }
}

#[test]
fn the_bump_mismatch_names_the_bump_and_what_is_needed_and_needs_a_breaking_marker() {
    let plan = plan_with_summary(
        Severity::Patch,
        Version::semver(1, 2, 0),
        "Drops it.\n\nBreaking: `--old` is gone.",
    );
    let finding = build_release_preview(&plan)
        .findings
        .into_iter()
        .find(|finding| finding.id == FindingId::BreakingBumpMismatch)
        .expect("flagged");
    assert_eq!(
        finding.message,
        "Marked Breaking, but this change bumps only `patch`; a breaking change needs `major`."
    );
    assert_eq!(finding.packages, ["core-crate"]);
    // An Action marker or no marker at all says nothing about the bump.
    for summary in ["Fix.\n\nAction: re-run init.", "Fix."] {
        let plan = plan_with_summary(Severity::Patch, Version::semver(1, 2, 0), summary);
        assert!(!ids(&build_release_preview(&plan)).contains(&FindingId::BreakingBumpMismatch));
    }
}

#[test]
fn an_action_marker_alone_keeps_the_compatibility_claim() {
    let plan = plan_with_summary(
        Severity::Patch,
        Version::semver(1, 0, 0),
        "Fix.\n\nAction: re-run init.",
    );

    assert_eq!(
        ids(&build_release_preview(&plan)),
        [FindingId::Compatible, FindingId::ActionRequired]
    );
}

#[test]
fn a_marker_in_code_or_a_list_is_not_a_finding() {
    let plan = plan_with_summary(
        Severity::Patch,
        Version::semver(1, 0, 0),
        "Fix.\n\n```md\nBreaking: example\n```\n\n- Action: example",
    );

    assert_eq!(ids(&build_release_preview(&plan)), [FindingId::Compatible]);
}

#[test]
fn unreleased_changes_become_one_finding_naming_the_packages() {
    let plan = plan_with_summary(Severity::Patch, Version::semver(1, 0, 0), "Fix.");
    let preview = build_release_preview(&plan).with_unreleased(vec![
        UnreleasedChange {
            package: "a".to_owned(),
            files: 3,
        },
        UnreleasedChange {
            package: "b".to_owned(),
            files: 1,
        },
    ]);

    let finding = preview
        .findings
        .iter()
        .find(|finding| finding.id == FindingId::ChangedNotReleasing)
        .expect("a finding");
    assert_eq!(finding.packages, ["a", "b"]);
    assert_eq!(finding.level, FindingLevel::Pause);

    let none = build_release_preview(&plan).with_unreleased(vec![]);
    assert!(!ids(&none).contains(&FindingId::ChangedNotReleasing));
}

#[test]
fn a_plan_that_refused_becomes_a_finding_that_stops_the_release() {
    let plan = VersionPlan {
        bumps: vec![bump(Severity::Patch)],
        rewrites: vec![],
        platform_writes: vec![],
        optional_dep_updates: vec![],
        changelog_writes: vec![],
        consumed_changesets: vec![],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        pre_state_update: None,
        pre_json_path: std::path::PathBuf::new(),
        pre_json_original_text: None,
        delete_pre_json: None,
        diagnostics: vec![],
    };
    let preview = build_release_preview(&plan).with_publish(PublishOutlook::Blocked {
        code: Some("E320".to_owned()),
        message: "no".to_owned(),
    });

    let stop: Vec<&Finding> = preview
        .findings
        .iter()
        .filter(|f| f.level == FindingLevel::Stop)
        .collect();
    assert_eq!(stop.len(), 1);
    assert_eq!(stop[0].id, FindingId::ReleaseBlocked);
    assert_eq!(stop[0].message, "E320: no");
}

#[test]
fn the_publish_outlook_is_left_out_of_a_preview_that_has_none_and_round_trips_when_present() {
    let plan = VersionPlan {
        bumps: vec![bump(Severity::Patch)],
        rewrites: vec![],
        platform_writes: vec![],
        optional_dep_updates: vec![],
        changelog_writes: vec![],
        consumed_changesets: vec![],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        pre_state_update: None,
        pre_json_path: std::path::PathBuf::new(),
        pre_json_original_text: None,
        delete_pre_json: None,
        diagnostics: vec![],
    };
    let bare = build_release_preview(&plan);
    let json = serde_json::to_string(&bare).unwrap();
    assert!(!json.contains("publish"), "{json}");
    assert_eq!(ReleasePreview::from_json(&json).unwrap(), bare);

    let with = bare.with_publish(PublishOutlook::Planned {
        releases: vec![],
        notes: vec!["n".to_owned()],
        versioned_only: vec!["p".to_owned()],
    });
    assert_eq!(
        ReleasePreview::from_json(&serde_json::to_string(&with).unwrap()).unwrap(),
        with
    );
}

/// `rename_all` on the enum renames variants, not the fields inside them, so the key is renamed on the field.
#[test]
fn versioned_only_is_stored_as_the_documented_camel_case_key() {
    let outlook = PublishOutlook::Planned {
        releases: vec![],
        notes: vec![],
        versioned_only: vec!["private-crate".to_owned()],
    };
    let json = serde_json::to_value(&outlook).unwrap();
    assert_eq!(json["versionedOnly"], serde_json::json!(["private-crate"]), "{json}");
    assert!(json.get("versioned_only").is_none(), "{json}");

    let loaded: PublishOutlook = serde_json::from_value(json).unwrap();
    assert_eq!(loaded, outlook);
}

#[test]
fn a_stored_planned_outlook_without_versioned_only_still_loads() {
    let json = format!(
        r#"{{"schemaVersion":{RELEASE_PREVIEW_SCHEMA_VERSION},"packages":[],"changes":[],"bystanders":[],"findings":[],"publish":{{"kind":"planned","releases":[],"notes":["n"]}}}}"#
    );
    let preview = ReleasePreview::from_json(&json).unwrap();
    assert_eq!(
        preview.publish,
        Some(PublishOutlook::Planned {
            releases: vec![],
            notes: vec!["n".to_owned()],
            versioned_only: vec![],
        })
    );
}

#[test]
fn preview_serializes_with_a_schema_version_and_tagged_change_kinds() {
    let plan = VersionPlan {
        bumps: vec![bump(Severity::Patch)],
        rewrites: vec![],
        platform_writes: vec![],
        optional_dep_updates: vec![],
        changelog_writes: vec![],
        consumed_changesets: vec![],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        pre_state_update: None,
        pre_json_path: std::path::PathBuf::new(),
        pre_json_original_text: None,
        delete_pre_json: None,
        diagnostics: vec![],
    };
    let json = serde_json::to_value(build_release_preview(&plan)).unwrap();
    assert_eq!(json["schemaVersion"], RELEASE_PREVIEW_SCHEMA_VERSION);
    assert_eq!(json["changes"][0]["kind"]["kind"], "fallback");
    assert_eq!(json["findings"][0]["id"], "compatible");
}

/// The preview is read back without the dependency's ecosystem, so a cascade target is kept as the text it renders.
#[test]
fn a_cascade_target_reads_back_as_the_version_text_it_was_written_with() {
    let plan = VersionPlan {
        bumps: vec![PlannedBump {
            trigger: Some(BumpReason::Cascade {
                via: PackageId::parse("pypi/core").unwrap(),
                dep_kind: callisto_model::DepKind::Runtime,
                spec: ">=1.0".to_owned(),
                dependency_to: Version::parse_for_ecosystem("1.0.0-rc1", callisto_model::Ecosystem::Pypi).unwrap(),
            }),
            ..bump(Severity::Patch)
        }],
        rewrites: vec![],
        platform_writes: vec![],
        optional_dep_updates: vec![],
        changelog_writes: vec![],
        consumed_changesets: vec![],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        pre_state_update: None,
        pre_json_path: std::path::PathBuf::new(),
        pre_json_original_text: None,
        delete_pre_json: None,
        diagnostics: vec![],
    };
    let preview = build_release_preview(&plan);
    let read = ReleasePreview::from_json(&serde_json::to_string(&preview).unwrap()).unwrap();
    assert_eq!(read, preview);
    let Some(BumpReason::Cascade { dependency_to, .. }) = &read.packages[0].reason else {
        panic!("expected a cascade reason");
    };
    assert_eq!(dependency_to, "1.0.0rc1");
}

#[test]
fn preview_rejects_a_cascade_target_that_is_not_a_version() {
    let reason = r#"{"kind":"cascade","via":"pypi/core","depKind":"runtime","spec":">=1.0","dependencyTo":"TARGET"}"#;
    let package = r#"{"name":"app","releaseId":null,"ecosystem":"pypi","from":"1.0.0","to":"1.0.1","severity":"patch","reason":REASON}"#
        .replace("REASON", reason);
    let fallback = r#"{"kind":{"kind":"fallback","reason":REASON},"members":[]}"#.replace("REASON", reason);
    for (packages, changes) in [(package.as_str(), ""), ("", fallback.as_str())] {
        let json = format!(
            r#"{{"schemaVersion":{RELEASE_PREVIEW_SCHEMA_VERSION},"packages":[{packages}],"changes":[{changes}],"bystanders":[],"findings":[]}}"#
        );
        assert!(
            ReleasePreview::from_json(&json.replace("TARGET", "1.0.0rc1")).is_ok(),
            "{json}"
        );
        assert!(
            ReleasePreview::from_json(&json.replace("TARGET", "not a version")).is_err(),
            "{json}"
        );
    }
}

#[test]
fn from_json_reports_unsupported_schema_version_before_field_errors() {
    let err = ReleasePreview::from_json(r#"{"schemaVersion": 99}"#).unwrap_err();
    assert_eq!(
        err,
        format!("schemaVersion 99 is not the supported {RELEASE_PREVIEW_SCHEMA_VERSION}")
    );
}

#[test]
fn finding_id_serializes_to_exact_kebab_case_wire_strings() {
    let cases = [
        (FindingId::MajorBump, "major-bump"),
        (FindingId::PreOneMinor, "pre-1.0-minor"),
        (FindingId::Compatible, "compatible"),
        (FindingId::ReleaseBlocked, "release-blocked"),
        (FindingId::BreakingMarker, "breaking-marker"),
        (FindingId::ActionRequired, "action-required"),
        (FindingId::BreakingBumpMismatch, "breaking-bump-mismatch"),
        (FindingId::ChangedNotReleasing, "changed-not-releasing"),
    ];
    for (id, wire) in cases {
        assert_eq!(serde_json::to_value(id).unwrap(), serde_json::json!(wire));
        assert_eq!(
            serde_json::from_value::<FindingId>(serde_json::json!(wire)).unwrap(),
            id
        );
    }
}

#[test]
fn synthetic_entries_for_distinct_packages_do_not_collide() {
    let make_bump = |name: &str, commits: usize| {
        let pkg = PackageId::parse(name).unwrap();
        let bump = PlannedBump {
            package: pkg.clone(),
            writes: vec![VersionWriteTarget::Manifest(std::path::PathBuf::from(format!(
                "{name}/Cargo.toml"
            )))],
            trigger: Some(BumpReason::Inference {
                commits,
                remapped: false,
            }),
            ..bump(Severity::Patch)
        };
        let write = crate::plan::ChangelogWrite {
            changelog_path: std::path::PathBuf::from(format!("{name}/CHANGELOG.md")),
            input: crate::changelog::ChangelogInput {
                package: pkg,
                to: Some(Version::semver(1, 0, 1)),
                entries: vec![crate::changelog::ChangelogEntry {
                    severity: Severity::Patch,
                    source: crate::changelog::ChangeSource::Synthetic {
                        summary: format!("Inferred version bump ({commits} commit(s))"),
                    },
                }],
                style: Default::default(),
            },
        };
        (bump, write)
    };
    let (bump_a, write_a) = make_bump("alpha", 1);
    let (bump_b, write_b) = make_bump("beta", 3);
    let plan = VersionPlan {
        bumps: vec![bump_a, bump_b],
        rewrites: vec![],
        platform_writes: vec![],
        optional_dep_updates: vec![],
        changelog_writes: vec![write_a, write_b],
        consumed_changesets: vec![],
        archived_changesets: Vec::new(),
        inferred: Default::default(),
        pre_state_update: None,
        pre_json_path: std::path::PathBuf::new(),
        pre_json_original_text: None,
        delete_pre_json: None,
        diagnostics: vec![],
    };

    let preview = build_release_preview(&plan);
    assert_eq!(
        preview.changes.len(),
        2,
        "synthetic entries must stay per-package fallbacks: {:?}",
        preview.changes
    );
    assert!(preview
        .changes
        .iter()
        .all(|c| matches!(c.kind, ChangeKind::Fallback { .. }) && c.members.len() == 1));
}
