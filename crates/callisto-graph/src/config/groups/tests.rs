use super::*;

fn raw_group(name: &str, members: &[&str]) -> RawGroup {
    RawGroup {
        name: GroupName(name.to_string()),
        members: members.iter().map(|s| s.to_string()).collect(),
    }
}

#[test]
fn validate_syntactic_accepts_disjoint_fixed_and_linked_groups() {
    let raw = RawGroupTable {
        fixed: vec![raw_group("fixed-a", &["pkg-a", "pkg-b"])],
        linked: vec![raw_group("linked-a", &["pkg-c", "pkg-d"])],
    };
    assert!(GroupTable::validate_syntactic(&raw).is_ok());
}

#[test]
fn validate_syntactic_rejects_duplicate_name_within_fixed() {
    let raw = RawGroupTable {
        fixed: vec![raw_group("dup", &["pkg-a"]), raw_group("dup", &["pkg-b"])],
        linked: vec![],
    };
    let err = GroupTable::validate_syntactic(&raw).unwrap_err();
    assert!(matches!(err, ConfigError::DuplicateGroupName { group } if group.as_str() == "dup"));
}

/// A fixed group and a linked group sharing the same name must also be
/// rejected -- the duplicate-name check spans both kinds via one shared
/// `seen_names` set, not just within a single kind.
#[test]
fn validate_syntactic_rejects_duplicate_name_across_fixed_and_linked() {
    let raw = RawGroupTable {
        fixed: vec![raw_group("dup", &["pkg-a"])],
        linked: vec![raw_group("dup", &["pkg-b"])],
    };
    let err = GroupTable::validate_syntactic(&raw).unwrap_err();
    assert!(matches!(err, ConfigError::DuplicateGroupName { group } if group.as_str() == "dup"));
}

#[test]
fn validate_syntactic_rejects_empty_fixed_group() {
    let raw = RawGroupTable {
        fixed: vec![raw_group("empty", &[])],
        linked: vec![],
    };
    let err = GroupTable::validate_syntactic(&raw).unwrap_err();
    assert!(matches!(err, ConfigError::EmptyGroup { group } if group.as_str() == "empty"));
}

#[test]
fn validate_syntactic_rejects_empty_linked_group() {
    let raw = RawGroupTable {
        fixed: vec![],
        linked: vec![raw_group("empty", &[])],
    };
    let err = GroupTable::validate_syntactic(&raw).unwrap_err();
    assert!(matches!(err, ConfigError::EmptyGroup { group } if group.as_str() == "empty"));
}

#[test]
fn validate_syntactic_rejects_conflicting_member_within_fixed() {
    let raw = RawGroupTable {
        fixed: vec![raw_group("a", &["shared"]), raw_group("b", &["shared"])],
        linked: vec![],
    };
    let err = GroupTable::validate_syntactic(&raw).unwrap_err();
    assert!(matches!(err, ConfigError::ConflictingGroupNames { member, .. } if member == "shared"));
}

#[test]
fn validate_syntactic_rejects_conflicting_member_within_linked() {
    let raw = RawGroupTable {
        fixed: vec![],
        linked: vec![raw_group("a", &["shared"]), raw_group("b", &["shared"])],
    };
    let err = GroupTable::validate_syntactic(&raw).unwrap_err();
    assert!(matches!(err, ConfigError::ConflictingGroupNames { member, .. } if member == "shared"));
}

/// A group listing the same member twice is a distinct condition from two
/// different groups conflicting, and gets its own variant and message.
#[test]
fn validate_syntactic_rejects_member_repeated_within_one_group() {
    let raw = RawGroupTable {
        fixed: vec![raw_group("a", &["shared", "shared"])],
        linked: vec![],
    };
    let err = GroupTable::validate_syntactic(&raw).unwrap_err();
    assert!(
        matches!(err, ConfigError::DuplicateMemberInGroup { ref group, ref member } if group.as_str() == "a" && member == "shared")
    );
}

/// The cross-kind check is one-directional: a linked group's member
/// conflicting with an already-declared fixed group's member must be
/// rejected (this is the asymmetric behavior `validate_syntactic`'s
/// single shared `claimed` map -- populated fixed-then-linked --
/// reproduces from the original two-separate-maps version).
#[test]
fn validate_syntactic_rejects_linked_member_already_claimed_by_fixed() {
    let raw = RawGroupTable {
        fixed: vec![raw_group("fixed-a", &["shared"])],
        linked: vec![raw_group("linked-a", &["shared"])],
    };
    let err = GroupTable::validate_syntactic(&raw).unwrap_err();
    match err {
        ConfigError::ConflictingGroupNames { group, other, member } => {
            assert_eq!(group.as_str(), "linked-a");
            assert_eq!(other.as_str(), "fixed-a");
            assert_eq!(member, "shared");
        }
        other => panic!("expected ConflictingGroupNames, got {other:?}"),
    }
}

fn group_def(name: &str, kind: GroupKind, members: &[&str]) -> GroupDef {
    GroupDef {
        name: GroupName(name.to_string()),
        kind,
        members: members
            .iter()
            .map(|m| GroupMember::Package(PackageId::bare(*m).unwrap()))
            .collect(),
    }
}

#[test]
fn try_from_groups_accepts_disjoint_groups() {
    let table = GroupTable::try_from_groups(
        vec![group_def("f", GroupKind::Fixed, &["a", "b"])],
        vec![group_def("l", GroupKind::Linked, &["c"])],
    )
    .unwrap();
    assert_eq!(table.fixed_of.len(), 2);
    assert_eq!(table.linked_of.len(), 1);
}

#[test]
fn try_from_groups_rejects_a_package_claimed_by_a_fixed_and_a_linked_group() {
    let err = GroupTable::try_from_groups(
        vec![group_def("f", GroupKind::Fixed, &["a"])],
        vec![group_def("l", GroupKind::Linked, &["a"])],
    )
    .unwrap_err();
    assert!(matches!(err, ConfigError::ConflictingGroupNames { .. }), "{err:?}");
}

#[test]
fn try_from_groups_rejects_a_package_claimed_by_two_fixed_groups() {
    let err = GroupTable::try_from_groups(
        vec![
            group_def("one", GroupKind::Fixed, &["a"]),
            group_def("two", GroupKind::Fixed, &["a"]),
        ],
        vec![],
    )
    .unwrap_err();
    assert!(matches!(err, ConfigError::ConflictingGroupNames { .. }), "{err:?}");
}

fn platform_member(owner: &str, name: &str) -> GroupMember {
    GroupMember::PlatformManifest {
        owner: PackageId::bare(owner).unwrap(),
        role: ManifestRole::Canonical,
        path: PathBuf::from(format!("platform/{name}/package.json")),
        name: name.to_string(),
    }
}

#[test]
fn try_from_groups_accepts_a_group_made_only_of_platform_manifests() {
    let group = GroupDef {
        name: GroupName("platforms".to_string()),
        kind: GroupKind::Fixed,
        members: vec![platform_member("lib", "lib.linux-x64-gnu")],
    };
    assert!(GroupTable::try_from_groups(vec![group], vec![]).is_ok());
}

#[test]
fn try_from_groups_rejects_a_platform_manifest_claimed_by_two_groups() {
    let one = GroupDef {
        name: GroupName("one".to_string()),
        kind: GroupKind::Fixed,
        members: vec![platform_member("lib", "lib.linux-x64-gnu")],
    };
    let two = GroupDef {
        name: GroupName("two".to_string()),
        kind: GroupKind::Linked,
        members: vec![platform_member("lib", "lib.linux-x64-gnu")],
    };
    let err = GroupTable::try_from_groups(vec![one], vec![two]).unwrap_err();
    assert!(matches!(err, ConfigError::ConflictingGroupNames { .. }), "{err:?}");
}

#[test]
fn try_from_groups_rejects_empty_and_repeated_groups() {
    let empty = GroupTable::try_from_groups(vec![group_def("f", GroupKind::Fixed, &[])], vec![]).unwrap_err();
    assert!(matches!(empty, ConfigError::EmptyGroup { .. }), "{empty:?}");

    let repeated = GroupTable::try_from_groups(
        vec![group_def("same", GroupKind::Fixed, &["a"])],
        vec![group_def("same", GroupKind::Linked, &["b"])],
    )
    .unwrap_err();
    assert!(
        matches!(repeated, ConfigError::DuplicateGroupName { .. }),
        "{repeated:?}"
    );
}
