use std::path::PathBuf;

use callisto_model::format::{Changeset, Entry};
use callisto_model::{Ecosystem, ReleaseTrigger, Severity};

use super::*;

#[test]
fn test_status_package_record_structure() {
    let rec = callisto_model::StatusPackageRecord {
        package: callisto_model::PackageId::parse("test-pkg").unwrap(),
        current_version: callisto_model::Version::semver(1, 0, 0),
        last_tag: None,
        last_released_version: None,
        pending_severity: Some(callisto_model::Severity::Minor),
        changed_since_last_tag: false,
        release_trigger: ReleaseTrigger::Changeset,
        pending_changesets: vec!["my-changeset".to_string()],
    };
    assert_eq!(rec.pending_changesets.len(), 1);
    assert_eq!(rec.pending_severity, Some(callisto_model::Severity::Minor));
}

fn make_package(ecosystem: Ecosystem, name: &str) -> Package {
    Package {
        id: PackageId::Prefixed {
            ecosystem,
            name: name.to_string(),
        },
        manifests: Vec::new(),
        changelog: None,
        release_trigger: ReleaseTrigger::Changeset,
        publish_to: Vec::new(),
        tag_template: None,
    }
}

fn make_loaded_changeset(name: &str, severity: Severity) -> LoadedChangeset {
    LoadedChangeset {
        path: PathBuf::from(format!("{name}-changeset.md")),
        id: format!("{name}-changeset"),
        changeset: Changeset {
            entries: vec![Entry {
                name: name.to_string(),
                severity,
            }],
            summary: "test summary".to_string(),
        },
        text: String::new(),
    }
}

/// Index as `ManifestWalkResolver::build` would register each package's own manifest names.
fn identity_for(entries: &[(Ecosystem, &str, &Package)]) -> IdentityIndex {
    let mut index = IdentityIndex::default();
    for (eco, name, pkg) in entries {
        index
            .native_mut()
            .insert(callisto_model::NativeName::new(*eco, name), pkg.id.clone());
    }
    index
}

/// A bare entry naming a name shared by two promoted packages attaches to neither;
/// `changeset_wellformedness_diagnostics` reports it instead.
#[test]
fn test_resolve_pending_changesets_ambiguous_bare_name_is_skipped() {
    let cargo_foo = make_package(Ecosystem::Cargo, "foo");
    let npm_foo = make_package(Ecosystem::Npm, "foo");
    let identity = identity_for(&[(Ecosystem::Cargo, "foo", &cargo_foo), (Ecosystem::Npm, "foo", &npm_foo)]);
    let loaded = vec![make_loaded_changeset("foo", Severity::Minor)];

    let pending = resolve_pending_changesets([&cargo_foo, &npm_foo].into_iter(), &identity, &loaded).unwrap();

    assert!(pending.is_empty());
}

#[test]
fn test_resolve_pending_changesets_unambiguous_bare_name_resolves() {
    let cargo_foo = make_package(Ecosystem::Cargo, "foo");
    let identity = identity_for(&[(Ecosystem::Cargo, "foo", &cargo_foo)]);
    let loaded = vec![make_loaded_changeset("foo", Severity::Major)];

    let pending = resolve_pending_changesets([&cargo_foo].into_iter(), &identity, &loaded).unwrap();

    let names = pending.get(&cargo_foo.id).expect("package should be present");
    assert_eq!(names, &vec!["foo-changeset".to_string()]);
}

/// Two selectors for one package fold into one record carrying the higher severity.
#[test]
fn test_resolve_pending_changesets_resolves_a_secondary_native_name() {
    let owner = make_package(Ecosystem::Cargo, "x-core");
    let identity = identity_for(&[
        (Ecosystem::Cargo, "x-core", &owner),
        (Ecosystem::Npm, "@x/core", &owner),
    ]);
    let mut one = make_loaded_changeset("@x/core", Severity::Minor);
    one.changeset.entries.push(Entry {
        name: "npm/@x/core".to_string(),
        severity: Severity::Patch,
    });
    let loaded = vec![one];

    let pending = resolve_pending_changesets([&owner].into_iter(), &identity, &loaded).unwrap();

    let names = pending.get(&owner.id).expect("owner should be present");
    assert_eq!(names, &vec!["core-changeset".to_string()]);
}

#[test]
fn test_resolve_pending_changesets_qualified_selector_for_a_missing_ecosystem_is_skipped() {
    let owner = make_package(Ecosystem::Cargo, "foo");
    let identity = identity_for(&[(Ecosystem::Cargo, "foo", &owner)]);
    let loaded = vec![make_loaded_changeset("npm/foo", Severity::Minor)];

    let pending = resolve_pending_changesets([&owner].into_iter(), &identity, &loaded).unwrap();

    assert!(pending.is_empty());
}

#[test]
fn test_wellformedness_reports_unknown_for_a_qualified_selector_the_package_lacks() {
    let owner = make_package(Ecosystem::Cargo, "foo");
    let identity = identity_for(&[(Ecosystem::Cargo, "foo", &owner)]);
    let loaded = vec![make_loaded_changeset("npm/foo", Severity::Minor)];

    let diagnostics = changeset_wellformedness_diagnostics([&owner].into_iter(), &identity, &loaded).unwrap();

    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, DiagnosticCode::UnknownPackage);
}

#[test]
fn test_wellformedness_accepts_a_secondary_native_name_and_flags_ambiguity() {
    let owner = make_package(Ecosystem::Cargo, "x");
    let other = make_package(Ecosystem::Cargo, "shared");
    let identity = identity_for(&[
        (Ecosystem::Cargo, "x", &owner),
        (Ecosystem::Npm, "shared", &owner),
        (Ecosystem::Cargo, "shared", &other),
    ]);
    let ok = vec![make_loaded_changeset("npm/shared", Severity::Minor)];
    let diagnostics = changeset_wellformedness_diagnostics([&owner, &other].into_iter(), &identity, &ok).unwrap();
    assert!(diagnostics.is_empty(), "{diagnostics:?}");

    let ambiguous = vec![make_loaded_changeset("shared", Severity::Minor)];
    let diagnostics =
        changeset_wellformedness_diagnostics([&owner, &other].into_iter(), &identity, &ambiguous).unwrap();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, DiagnosticCode::AmbiguousPackageName);
}
