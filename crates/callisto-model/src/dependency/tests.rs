use super::*;
use crate::{Ecosystem, VersionGrammar};

#[test]
fn dep_spec_render_covers_every_variant() {
    let exact = DepSpec::Exact(Version::parse("1.2.3", VersionGrammar::SemVer).unwrap());
    assert_eq!(exact.render(), "1.2.3");

    let range = DepSpec::Range(VersionReq::parse("^1.0", Ecosystem::Cargo).unwrap(), "^1.0".to_string());
    assert_eq!(range.render(), "^1.0");

    for kind in [WorkspaceKind::Pnpm, WorkspaceKind::Yarn, WorkspaceKind::Npm] {
        assert_eq!(DepSpec::Workspace(kind).render(), "workspace:*", "kind={kind:?}");
    }

    assert_eq!(
        DepSpec::Catalog(Some("react18".to_string())).render(),
        "catalog:react18"
    );
    assert_eq!(DepSpec::Catalog(None).render(), "catalog:");

    let cargo_bare = DepSpec::CargoBare(Version::parse("2.0.0", VersionGrammar::SemVer).unwrap());
    assert_eq!(cargo_bare.render(), "2.0.0");

    assert_eq!(
        DepSpec::Opaque("git+https://example.com/repo".to_string()).render(),
        "git+https://example.com/repo"
    );
}

#[test]
fn workspace_protocol_keeps_suffix_and_identity_source() {
    for suffix in ["", "*", "^", "~", "^0.2.3", "@scope/lib@~0.2.3", "../lib"] {
        let workspace = WorkspaceSpec {
            kind: WorkspaceKind::Pnpm,
            suffix: suffix.to_string(),
        };
        let spec = DepSpec::WorkspaceProtocol(workspace);
        assert_eq!(spec.render(), format!("workspace:{suffix}"));
        assert_eq!(
            serde_json::to_value(&spec).unwrap(),
            serde_json::json!({ "workspaceProtocol": { "kind": "pnpm", "suffix": suffix } })
        );
    }
    let alias = WorkspaceSpec {
        kind: WorkspaceKind::Pnpm,
        suffix: "@scope/lib@^0.2.3".into(),
    };
    assert_eq!(alias.alias(), Some("@scope/lib"));
    assert_eq!(alias.relative_path(), None);
    assert_eq!(alias.range(), Some("^0.2.3"));
    assert_eq!(alias.with_range("^0.3.0").suffix, "@scope/lib@^0.3.0");
    let relative = WorkspaceSpec {
        kind: WorkspaceKind::Pnpm,
        suffix: "../lib@dev".into(),
    };
    assert_eq!(relative.alias(), None);
    assert_eq!(relative.relative_path(), Some("../lib@dev"));
    assert_eq!(relative.range(), None);
}

#[test]
fn workspace_shorthand_covers_current_versions_including_prereleases() {
    for suffix in ["", "*", "^", "~", "lib@*", "@scope/lib@^", "../lib"] {
        let workspace = WorkspaceSpec {
            kind: WorkspaceKind::Pnpm,
            suffix: suffix.into(),
        };
        for raw in ["0.0.1", "0.3.0", "2.0.0", "0.0.0-canary.1"] {
            assert_eq!(
                workspace
                    .coverage(&Version::parse(raw, VersionGrammar::SemVer).unwrap())
                    .unwrap(),
                Coverage::Covers,
                "{suffix}: {raw}"
            );
        }
    }
}

#[test]
fn workspace_explicit_ranges_use_npm_bounds_and_exact_pins() {
    for (suffix, candidate, expected) in [
        ("0.2.3", "0.2.4", Coverage::DoesNotCover),
        ("0.2.3", "0.2.3", Coverage::Covers),
        ("^0.2.3", "0.2.9", Coverage::Covers),
        ("^0.2.3", "0.3.0", Coverage::DoesNotCover),
        ("^0.0.3", "0.0.4", Coverage::DoesNotCover),
        ("~0.2.3", "0.3.0", Coverage::DoesNotCover),
        ("1.2", "1.3.0", Coverage::DoesNotCover),
        ("1.2", "1.2.9", Coverage::Covers),
        ("@scope/lib@^0.2.3", "0.3.0", Coverage::DoesNotCover),
        ("^0.2.3", "0.2.4-canary.1", Coverage::DoesNotCover),
        ("https://example.com/lib.tgz", "1.0.0", Coverage::Unknown),
        ("^1.0.0 || ^2.0.0", "1.9.9", Coverage::Covers),
        ("^1.0.0 || ^2.0.0", "2.0.0", Coverage::Covers),
        ("^1.0.0 || ^2.0.0", "3.0.0", Coverage::DoesNotCover),
        ("^1.0.0 || ^2.0.0 || ^4.0.0", "4.1.0", Coverage::Covers),
        ("@scope/lib@^1.0.0 || ^2.0.0", "3.0.0", Coverage::DoesNotCover),
        ("1.2.3 || 2.0.0", "1.2.4", Coverage::DoesNotCover),
        ("1.2.3 || 2.0.0", "2.0.0", Coverage::Covers),
        ("^1.0.0 || ^2.0.0", "2.0.0-beta.1", Coverage::DoesNotCover),
        ("^1.0.0 || nonsense", "1.2.3", Coverage::Unknown),
        ("^1.0.0 ||", "1.2.3", Coverage::Unknown),
        ("|| ^1.0.0", "1.2.3", Coverage::Unknown),
        ("^1.0.0 | ^2.0.0", "1.2.3", Coverage::Unknown),
    ] {
        let version = Version::parse(candidate, VersionGrammar::SemVer).unwrap();
        for kind in [WorkspaceKind::Pnpm, WorkspaceKind::Npm] {
            let workspace = WorkspaceSpec {
                kind,
                suffix: suffix.into(),
            };
            assert_eq!(
                workspace.coverage(&version).unwrap(),
                expected,
                "{kind:?}: {suffix}: {candidate}"
            );
        }
    }
}

#[test]
fn workspace_shorthand_publishes_as_a_range_on_the_current_version() {
    let current = Version::parse("1.2.3", VersionGrammar::SemVer).unwrap();
    for (suffix, published) in [
        ("*", "1.2.3"),
        ("^", "^1.2.3"),
        ("~", "~1.2.3"),
        ("../lib", "../lib"),
        ("lib@^", "lib@^1.2.3"),
        ("", ""),
        ("^1.0.0", "^1.0.0"),
    ] {
        let workspace = WorkspaceSpec {
            kind: WorkspaceKind::Pnpm,
            suffix: suffix.into(),
        };
        assert_eq!(workspace.published(&current).suffix, published, "{suffix}");
    }
}
