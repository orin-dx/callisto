use super::*;
use rstest::rstest;

#[rstest]
#[case("1.2.3", Severity::Patch, "1.2.4")]
#[case("1.2.3", Severity::Minor, "1.3.0")]
#[case("1.2.3", Severity::Major, "2.0.0")]
#[case("1.2.3", Severity::None, "1.2.3")]
#[case("1.2.3-alpha.0", Severity::Patch, "1.2.3")]
#[case("1.2.3-alpha.0", Severity::Minor, "1.3.0")]
#[case("1.2.3-alpha.0", Severity::Major, "2.0.0")]
#[case("1.0.0-beta.1", Severity::Patch, "1.0.0")]
#[case("1.0.0-beta.1", Severity::Minor, "1.0.0")]
#[case("1.0.0-beta.1", Severity::Major, "1.0.0")]
#[case("0.5.2", Severity::Major, "1.0.0")]
fn test_semver_bump_matrix(#[case] input: &str, #[case] sev: Severity, #[case] expected: &str) {
    let v = Version::parse(input, VersionGrammar::SemVer).unwrap();
    assert_eq!(SEMVER_VERSIONING.bump(&v, sev).unwrap().render(), expected);
}

#[test]
fn bump_prerelease_monotonic_counter() {
    let base = Version::parse("1.1.0", VersionGrammar::SemVer).unwrap();
    let cur = Version::parse("1.1.0", VersionGrammar::SemVer).unwrap();
    let pre0 = SEMVER_VERSIONING
        .bump_prerelease(&base, Severity::Patch, "next", &cur)
        .unwrap();
    assert_eq!(pre0.render(), "1.1.1-next.0");

    let pre1 = SEMVER_VERSIONING
        .bump_prerelease(&base, Severity::Patch, "next", &pre0)
        .unwrap();
    assert_eq!(pre1.render(), "1.1.1-next.1");
}

/// One counter per pre cycle, as in Changesets: a new release part continues the number.
#[rstest]
#[case(VersionGrammar::SemVer, "next", "1.0.1-next.0", "1.1.0-next.1")]
#[case(VersionGrammar::Pep440, "rc", "1.0.1rc0", "1.1.0rc1")]
#[case(VersionGrammar::Pep440, "next", "1.0.1.dev0", "1.1.0.dev1")]
fn bump_prerelease_counter_continues_across_release_parts(
    #[case] grammar: VersionGrammar,
    #[case] tag: &str,
    #[case] current: &str,
    #[case] expected: &str,
) {
    let versioning = versioning_for(grammar).unwrap();
    let base = Version::parse("1.0.0", grammar).unwrap();
    let current = Version::parse(current, grammar).unwrap();
    let next = versioning
        .bump_prerelease(&base, Severity::Minor, tag, &current)
        .unwrap();
    assert_eq!(next.render(), expected);
}

#[test]
fn versioning_for_pep440_returns_an_impl() {
    assert!(versioning_for(VersionGrammar::Pep440).is_some());
}

#[rstest]
// Plain releases: ordinary major/minor/patch arithmetic, same as SemVer.
#[case("1.2.3", Severity::Patch, "1.2.4")]
#[case("1.2.3", Severity::Minor, "1.3.0")]
#[case("1.2.3", Severity::Major, "2.0.0")]
#[case("1.2.3", Severity::None, "1.2.3")]
#[case("0.5.2", Severity::Major, "1.0.0")]
// Pre-releases (aN/bN/rcN) finalize toward the base release, mirroring the
// SemVer prerelease branch: a patch bump just drops the prerelease tag,
// minor/major only increment when the lower component is non-zero.
#[case("1.2.3a1", Severity::Patch, "1.2.3")]
#[case("1.2.3a1", Severity::Minor, "1.3.0")]
#[case("1.2.3b2", Severity::Major, "2.0.0")]
#[case("1.0.0rc1", Severity::Minor, "1.0.0")]
#[case("1.0.0rc1", Severity::Major, "1.0.0")]
// Dev-releases (.devN) precede the final release (PEP 440 ordering:
// devN < aN < bN < rcN < final), so they finalize the same way pre-releases do.
#[case("1.2.3.dev0", Severity::Patch, "1.2.3")]
#[case("1.2.3.dev0", Severity::Minor, "1.3.0")]
// A post-release outranks the final release (PEP 440), so a bump increments and drops the post segment.
#[case("1.2.3.post1", Severity::Patch, "1.2.4")]
#[case("1.2.3.post1", Severity::Minor, "1.3.0")]
// A post segment combined with dev still outranks the final release, so it bumps forward,
// never finalizing in place.
#[case("1.2.3.post1.dev1", Severity::Patch, "1.2.4")]
// A post segment on a pre-release still precedes the final release, so it finalizes in place.
#[case("1.2.3rc1.post1", Severity::Patch, "1.2.3")]
#[case("1.2.3rc1.post1.dev1", Severity::Patch, "1.2.3")]
#[case("1.2.3rc1.post1", Severity::Minor, "1.3.0")]
// Components past the third are dropped, so a pre-release of 1.2.3.4 still outranks 1.2.3 and bumps forward.
#[case("1.2.3.4rc1", Severity::Patch, "1.2.4")]
#[case("1.2.3.4rc1.post1", Severity::Patch, "1.2.4")]
// Epoch (N!) has no SemVer analogue and carries through unchanged.
#[case("1!2.0.0", Severity::Major, "1!3.0.0")]
#[case("1!2.0.0", Severity::Patch, "1!2.0.1")]
fn test_pep440_bump_matrix(#[case] input: &str, #[case] sev: Severity, #[case] expected: &str) {
    let v = Version::parse(input, VersionGrammar::Pep440).unwrap();
    let versioning = versioning_for(VersionGrammar::Pep440).expect("pep440 versioning should be registered");
    let bumped = versioning.bump(&v, sev).unwrap();
    assert_eq!(bumped.render(), expected);
    assert!(
        sev == Severity::None || bumped.compare(&v).unwrap().is_gt(),
        "{input} must move forward"
    );
}

#[test]
fn pep440_bump_rejects_non_pep440_grammar() {
    let v = Version::parse("1.2.3", VersionGrammar::SemVer).unwrap();
    let versioning = versioning_for(VersionGrammar::Pep440).unwrap();
    let err = versioning.bump(&v, Severity::Patch).unwrap_err();
    assert!(matches!(err, BumpError::NotPep440 { .. }));
}

#[test]
fn pep440_bump_prerelease_uses_recognized_letter_and_is_monotonic() {
    let versioning = versioning_for(VersionGrammar::Pep440).unwrap();
    let base = Version::parse("1.1.0", VersionGrammar::Pep440).unwrap();
    let cur = Version::parse("1.1.0", VersionGrammar::Pep440).unwrap();

    let pre0 = versioning.bump_prerelease(&base, Severity::Patch, "rc", &cur).unwrap();
    assert_eq!(pre0.render(), "1.1.1rc0");

    let pre1 = versioning.bump_prerelease(&base, Severity::Patch, "rc", &pre0).unwrap();
    assert_eq!(pre1.render(), "1.1.1rc1");
}

#[test]
fn pep440_bump_prerelease_falls_back_to_dev_for_unrecognized_tag() {
    let versioning = versioning_for(VersionGrammar::Pep440).unwrap();
    let base = Version::parse("1.1.0", VersionGrammar::Pep440).unwrap();
    let cur = Version::parse("1.1.0", VersionGrammar::Pep440).unwrap();

    let pre0 = versioning
        .bump_prerelease(&base, Severity::Patch, "next", &cur)
        .unwrap();
    assert_eq!(pre0.render(), "1.1.1.dev0");

    let pre1 = versioning
        .bump_prerelease(&base, Severity::Patch, "next", &pre0)
        .unwrap();
    assert_eq!(pre1.render(), "1.1.1.dev1");
}

/// Epoch + post + dev combined: the epoch carries through and the release bumps forward, since it is above 2.3.
#[rstest]
#[case("1!2.3.post1.dev1", Severity::Patch, "1!2.3.1")]
#[case("1!2.3.post1.dev1", Severity::Minor, "1!2.4.0")]
#[case("1!2.3.post1.dev1", Severity::Major, "1!3.0.0")]
fn test_pep440_bump_epoch_post_dev_combined(#[case] input: &str, #[case] sev: Severity, #[case] expected: &str) {
    let v = Version::parse(input, VersionGrammar::Pep440).unwrap();
    let versioning = versioning_for(VersionGrammar::Pep440).unwrap();
    assert_eq!(versioning.bump(&v, sev).unwrap().render(), expected);
}

/// A PEP 440 local version identifier (`+build.5`). Verified
/// empirically (not assumed from the doc comment): the local segment is
/// dropped cleanly by a bump, and the release arithmetic proceeds
/// normally on the release triple, matching the module doc comment's
/// claim that local labels are "always dropped by a bump".
#[rstest]
#[case("1.2.3+build.5", Severity::Patch, "1.2.4")]
#[case("1.2.3+build.5", Severity::Minor, "1.3.0")]
#[case("1.2.3+build.5", Severity::Major, "2.0.0")]
fn test_pep440_bump_drops_local_version_label(#[case] input: &str, #[case] sev: Severity, #[case] expected: &str) {
    let v = Version::parse(input, VersionGrammar::Pep440).unwrap();
    let versioning = versioning_for(VersionGrammar::Pep440).unwrap();
    assert_eq!(versioning.bump(&v, sev).unwrap().render(), expected);
}

/// All-zero `0.0.0` base version bumped by Minor/Major. Plain
/// (non-prerelease) releases go through the ordinary forward-bump branch,
/// which has no zero-guard and behaves like any other release. The
/// `patch == 0` / `minor == 0 && patch == 0` boundary guards only exist in
/// the prerelease-finalization branch, so they are exercised here with an
/// all-zero *prerelease* base (`0.0.0-alpha.0` / `0.0.0a1`), where the
/// guard causes the bump to collapse back to the unchanged base `0.0.0`
/// instead of advancing past it.
#[test]
fn semver_zero_base_plain_bump() {
    let v = Version::parse("0.0.0", VersionGrammar::SemVer).unwrap();
    assert_eq!(SEMVER_VERSIONING.bump(&v, Severity::Minor).unwrap().render(), "0.1.0");
    let v = Version::parse("0.0.0", VersionGrammar::SemVer).unwrap();
    assert_eq!(SEMVER_VERSIONING.bump(&v, Severity::Major).unwrap().render(), "1.0.0");
}

#[test]
fn semver_zero_base_prerelease_bump_hits_zero_guards() {
    let v = Version::parse("0.0.0-alpha.0", VersionGrammar::SemVer).unwrap();
    assert_eq!(SEMVER_VERSIONING.bump(&v, Severity::Minor).unwrap().render(), "0.0.0");
    let v = Version::parse("0.0.0-alpha.0", VersionGrammar::SemVer).unwrap();
    assert_eq!(SEMVER_VERSIONING.bump(&v, Severity::Major).unwrap().render(), "0.0.0");
}

#[test]
fn pep440_zero_base_plain_bump() {
    let versioning = versioning_for(VersionGrammar::Pep440).unwrap();
    let v = Version::parse("0.0.0", VersionGrammar::Pep440).unwrap();
    assert_eq!(versioning.bump(&v, Severity::Minor).unwrap().render(), "0.1.0");
    let v = Version::parse("0.0.0", VersionGrammar::Pep440).unwrap();
    assert_eq!(versioning.bump(&v, Severity::Major).unwrap().render(), "1.0.0");
}

#[test]
fn pep440_zero_base_prerelease_bump_hits_zero_guards() {
    let versioning = versioning_for(VersionGrammar::Pep440).unwrap();
    let v = Version::parse("0.0.0a1", VersionGrammar::Pep440).unwrap();
    assert_eq!(versioning.bump(&v, Severity::Minor).unwrap().render(), "0.0.0");
    let v = Version::parse("0.0.0a1", VersionGrammar::Pep440).unwrap();
    assert_eq!(versioning.bump(&v, Severity::Major).unwrap().render(), "0.0.0");
}

/// An undotted prerelease suffix such as `alpha1` (common in packages migrated from other
/// toolchains) must have its numeric suffix carried forward rather than reset to 0.
///
/// Note on SemVer ordering: `"alpha"` < `"alpha1"` lexicographically (the
/// dotted identifier `alpha` is a strict ASCII prefix of `alpha1`), so
/// `1.2.3-alpha.2 < 1.2.3-alpha1` per spec.  The invariant we can assert is
/// that the counter increments from the existing numeric suffix (not from 0),
/// so future same-format bumps remain monotonically increasing.
#[test]
fn bump_prerelease_from_undotted_tag_produces_higher_version() {
    // Use base="1.2.2" + Patch so that bump(base, Patch)="1.2.3", matching
    // the release segment of the current undotted prerelease versions below.
    let base = Version::parse("1.2.2", VersionGrammar::SemVer).unwrap();
    let buggy_base = Version::parse("1.2.3-alpha.0", VersionGrammar::SemVer).unwrap();

    // 1.2.3-alpha1 → 1.2.3-alpha.2  (numeric suffix 1 → counter = 2)
    let cur = Version::parse("1.2.3-alpha1", VersionGrammar::SemVer).unwrap();
    let result = SEMVER_VERSIONING
        .bump_prerelease(&base, Severity::Patch, "alpha", &cur)
        .unwrap();
    assert_eq!(result.render(), "1.2.3-alpha.2");
    // The result must be greater than the buggy alpha.0 output that the
    // pre-fix code would have produced, ensuring the sequence moves forward.
    assert_eq!(
        result.compare(&buggy_base).unwrap(),
        std::cmp::Ordering::Greater,
        "1.2.3-alpha.2 must be SemVer-greater than the buggy 1.2.3-alpha.0"
    );

    // 1.2.3-alpha9 → 1.2.3-alpha.10  (no off-by-one at boundary 9 → 10)
    let cur9 = Version::parse("1.2.3-alpha9", VersionGrammar::SemVer).unwrap();
    let result9 = SEMVER_VERSIONING
        .bump_prerelease(&base, Severity::Patch, "alpha", &cur9)
        .unwrap();
    assert_eq!(result9.render(), "1.2.3-alpha.10");
    assert_eq!(
        result9.compare(&buggy_base).unwrap(),
        std::cmp::Ordering::Greater,
        "1.2.3-alpha.10 must be SemVer-greater than the buggy 1.2.3-alpha.0"
    );
}

#[test]
fn pep440_parse_malformed_string_returns_err_not_panic() {
    let result = Version::parse("not-a-version", VersionGrammar::Pep440);
    assert!(result.is_err());
}

/// `Severity::None` applied to a post-tagged or dev-tagged input
/// leaves the version completely unchanged (early-return before any
/// finalize/bump-forward branch runs), same as it does for a plain
/// release.
#[rstest]
#[case("1.2.3.post1")]
#[case("1.2.3.dev0")]
#[case("1!2.3.post1.dev1")]
fn pep440_severity_none_leaves_post_and_dev_tagged_input_unchanged(#[case] input: &str) {
    let v = Version::parse(input, VersionGrammar::Pep440).unwrap();
    let versioning = versioning_for(VersionGrammar::Pep440).unwrap();
    assert_eq!(versioning.bump(&v, Severity::None).unwrap().render(), v.render());
}

#[test]
fn test_semver_bump_major_at_max_returns_error() {
    let input = format!("{}.0.0", u64::MAX);
    let v = Version::parse(&input, VersionGrammar::SemVer).unwrap();
    let err = SEMVER_VERSIONING.bump(&v, Severity::Major).unwrap_err();
    assert!(matches!(err, BumpError::Overflow { .. }));
}

#[test]
fn test_semver_bump_patch_at_max_returns_error() {
    let input = format!("1.2.{}", u64::MAX);
    let v = Version::parse(&input, VersionGrammar::SemVer).unwrap();
    let err = SEMVER_VERSIONING.bump(&v, Severity::Patch).unwrap_err();
    assert!(matches!(err, BumpError::Overflow { .. }));
}

#[test]
fn test_pep440_bump_at_max_returns_error() {
    let input = format!("{}.0.0", u64::MAX);
    let v = Version::parse(&input, VersionGrammar::Pep440).unwrap();
    let versioning = versioning_for(VersionGrammar::Pep440).unwrap();
    let err = versioning.bump(&v, Severity::Major).unwrap_err();
    assert!(matches!(err, BumpError::Overflow { .. }));
}
