use crate::{Severity, Version, VersionGrammar};

/// Trait for version arithmetic per versioning grammar.
pub trait Versioning: Send + Sync {
    fn bump(&self, current: &Version, severity: Severity) -> Result<Version, BumpError>;
    fn bump_prerelease(
        &self,
        base: &Version,
        severity: Severity,
        tag: &str,
        current: &Version,
    ) -> Result<Version, BumpError>;
}

/// SemVer versioning arithmetic implementation matching @changesets/cli semantics.
pub struct SemVerVersioning;

static SEMVER_VERSIONING: SemVerVersioning = SemVerVersioning;

/// PEP 440 versioning arithmetic implementation.
///
/// Bump semantics (deliberate, see the test matrix below):
/// - Release segment is `major.minor.patch`, matching SemVer's shape; any
///   4th+ segment is dropped by a bump.
/// - Epoch (`N!`) has no SemVer analogue -- carries through unchanged.
/// - Pre-releases (`aN`/`bN`/`rcN`) and dev-releases (`.devN`) sort
///   *before* the final release (PEP 440: `devN < aN < bN < rcN < final`),
///   so a bump finalizes them in place like the SemVer prerelease branch:
///   `Patch` drops the tag; `Minor`/`Major` advance the next component up
///   only when the lower one is already zero.
/// - Post-releases (`.postN`) sort *after* the final release (`final <
///   .postN`), so the base release is already shipped: a bump increments
///   normally (as if no pre/dev/post suffix existed) and drops the post
///   segment, rather than continuing the post sequence.
/// - Local version labels (`+localsuffix`) are always dropped.
pub struct Pep440Versioning;

static PEP440_VERSIONING: Pep440Versioning = Pep440Versioning;

pub fn versioning_for(grammar: VersionGrammar) -> &'static dyn Versioning {
    match grammar {
        VersionGrammar::SemVer => &SEMVER_VERSIONING,
        VersionGrammar::Pep440 => &PEP440_VERSIONING,
    }
}

impl Versioning for SemVerVersioning {
    fn bump(&self, current: &Version, severity: Severity) -> Result<Version, BumpError> {
        if current.grammar() != VersionGrammar::SemVer {
            return Err(BumpError::NotSemVer {
                raw: current.render().to_string(),
                grammar: current.grammar(),
            });
        }

        if severity == Severity::None {
            return Ok(current.clone());
        }

        let major = current.major().unwrap_or(0);
        let minor = current.minor().unwrap_or(0);
        let patch = current.patch().unwrap_or(0);

        let overflow = || BumpError::Overflow {
            raw: current.render().to_string(),
        };

        let (new_major, new_minor, new_patch) =
            bump_release_triple(major, minor, patch, severity, current.is_prerelease(), overflow)?;

        Ok(Version::semver(new_major, new_minor, new_patch))
    }

    fn bump_prerelease(
        &self,
        base: &Version,
        severity: Severity,
        tag: &str,
        current: &Version,
    ) -> Result<Version, BumpError> {
        if severity == Severity::None {
            return Ok(current.clone());
        }

        let release = self.bump(base, severity)?;
        let overflow = || BumpError::Overflow {
            raw: current.render().to_string(),
        };

        // One counter per pre cycle, as in Changesets: it continues across a change of the release part.
        let mut counter_suffix = None;
        if current.is_prerelease() {
            let current_raw = current.render();
            if let Some((_, pre_part)) = current_raw.split_once('-') {
                let dotted_prefix = format!("{tag}.");
                counter_suffix = pre_part
                    // Dotted form: e.g. "alpha.3" with tag "alpha" → "3"
                    .strip_prefix(&dotted_prefix)
                    // Undotted form: e.g. "alpha1" with tag "alpha" → "1"
                    .or_else(|| pre_part.strip_prefix(tag));
            }
        }
        let counter = next_counter(counter_suffix.and_then(|s| s.parse().ok()), overflow)?;

        let prerelease_str = format!("{}-{tag}.{counter}", release.render());
        let final_version =
            Version::parse(&prerelease_str, VersionGrammar::SemVer).map_err(|_err| BumpError::NotSemVer {
                raw: prerelease_str,
                grammar: VersionGrammar::SemVer,
            })?;

        Ok(final_version)
    }
}

impl Versioning for Pep440Versioning {
    fn bump(&self, current: &Version, severity: Severity) -> Result<Version, BumpError> {
        if current.grammar() != VersionGrammar::Pep440 {
            return Err(BumpError::NotPep440 {
                raw: current.render().to_string(),
                grammar: current.grammar(),
            });
        }

        if severity == Severity::None {
            return Ok(current.clone());
        }

        let parsed = parse_pep440(current)?;
        let epoch = parsed.epoch();
        let (major, minor, patch) = release_triple(&parsed);

        // Only a version below the triple it bumps from finalizes in place; `1.2.3.post1.dev1` is above 1.2.3.
        let finalize_in_place = parsed < pep440_rs::Version::new([major, minor, patch]).with_epoch(epoch);

        let overflow = || BumpError::Overflow {
            raw: current.render().to_string(),
        };

        let (new_major, new_minor, new_patch) =
            bump_release_triple(major, minor, patch, severity, finalize_in_place, overflow)?;

        let bumped = pep440_rs::Version::new([new_major, new_minor, new_patch]).with_epoch(epoch);
        render_pep440(bumped)
    }

    fn bump_prerelease(
        &self,
        base: &Version,
        severity: Severity,
        tag: &str,
        current: &Version,
    ) -> Result<Version, BumpError> {
        if severity == Severity::None {
            return Ok(current.clone());
        }

        let release = self.bump(base, severity)?;
        let release_str = release.render();

        // PEP 440 pre-release labels are restricted to alpha/beta/rc; an arbitrary
        // caller-supplied tag (e.g. "next") has no PEP 440 equivalent, so it falls
        // back to a dev-release, the closest "not yet final" concept PEP 440 has.
        let letter = pep440_prerelease_letter(tag);

        let overflow = || BumpError::Overflow {
            raw: current.render().to_string(),
        };
        let current = parse_pep440(current)?;
        let previous = match letter {
            Some(letter) => current
                .pre()
                .filter(|pre| {
                    letter
                        == match pre.kind {
                            pep440_rs::PrereleaseKind::Alpha => "a",
                            pep440_rs::PrereleaseKind::Beta => "b",
                            pep440_rs::PrereleaseKind::Rc => "rc",
                        }
                })
                .map(|pre| pre.number),
            None => current.dev(),
        };
        let counter = next_counter(previous, overflow)?;

        let prerelease_str = match letter {
            Some(letter) => format!("{release_str}{letter}{counter}"),
            None => format!("{release_str}.dev{counter}"),
        };

        Version::parse(&prerelease_str, VersionGrammar::Pep440).map_err(|e| BumpError::ComputedVersionInvalid {
            raw: prerelease_str,
            message: e.message,
        })
    }
}

/// Maps common pre-release tag spellings to their PEP 440 letter. PEP 440 only
/// recognizes alpha/beta/rc pre-releases; anything else has no direct mapping.
fn pep440_prerelease_letter(tag: &str) -> Option<&'static str> {
    match tag.to_ascii_lowercase().as_str() {
        "a" | "alpha" => Some("a"),
        "b" | "beta" => Some("b"),
        "rc" | "c" | "pre" | "preview" => Some("rc"),
        _ => None,
    }
}

fn parse_pep440(v: &Version) -> Result<pep440_rs::Version, BumpError> {
    v.raw()
        .parse::<pep440_rs::Version>()
        .map_err(|e| BumpError::ComputedVersionInvalid {
            raw: v.raw().to_string(),
            message: e.to_string(),
        })
}

fn release_triple(v: &pep440_rs::Version) -> (u64, u64, u64) {
    let release = v.release();
    (
        release.first().copied().unwrap_or(0),
        release.get(1).copied().unwrap_or(0),
        release.get(2).copied().unwrap_or(0),
    )
}

fn render_pep440(v: pep440_rs::Version) -> Result<Version, BumpError> {
    let rendered = v.to_string();
    Version::parse(&rendered, VersionGrammar::Pep440).map_err(|e| BumpError::ComputedVersionInvalid {
        raw: rendered,
        message: e.message,
    })
}

/// Shared major.minor.patch bump arithmetic for SemVer and PEP 440.
/// `finalize_in_place=true` finalizes an in-place pre/dev tag toward the base
/// release (advancing the next component up only when the lower one(s) are
/// already zero); `false` bumps the target component forward normally.
/// Severity::None is unreachable -- callers return early on it before this.
fn bump_release_triple(
    major: u64,
    minor: u64,
    patch: u64,
    severity: Severity,
    finalize_in_place: bool,
    overflow: impl Fn() -> BumpError,
) -> Result<(u64, u64, u64), BumpError> {
    if finalize_in_place {
        match severity {
            Severity::Patch => Ok((major, minor, patch)),
            Severity::Minor => {
                if patch == 0 {
                    Ok((major, minor, patch))
                } else {
                    Ok((major, minor.checked_add(1).ok_or_else(overflow)?, 0))
                }
            }
            Severity::Major => {
                if minor == 0 && patch == 0 {
                    Ok((major, minor, patch))
                } else {
                    Ok((major.checked_add(1).ok_or_else(overflow)?, 0, 0))
                }
            }
            Severity::None => unreachable!("callers return early on Severity::None before reaching this point"),
        }
    } else {
        match severity {
            Severity::Major => Ok((major.checked_add(1).ok_or_else(overflow)?, 0, 0)),
            Severity::Minor => Ok((major, minor.checked_add(1).ok_or_else(overflow)?, 0)),
            Severity::Patch => Ok((major, minor, patch.checked_add(1).ok_or_else(overflow)?)),
            Severity::None => unreachable!("callers return early on Severity::None before reaching this point"),
        }
    }
}

/// Parses `suffix` (text after a stripped tag/letter prefix) as the existing
/// prerelease counter and returns it incremented; `None` or non-numeric
/// means "no matching prefix", so counting starts fresh at 0.
fn next_counter(previous: Option<u64>, overflow: impl Fn() -> BumpError) -> Result<u64, BumpError> {
    match previous {
        Some(num) => num.checked_add(1).ok_or_else(overflow),
        None => Ok(0),
    }
}

#[derive(Clone, Debug, thiserror::Error, miette::Diagnostic, PartialEq, Eq)]
pub enum BumpError {
    #[error("bump requires a SemVer version; `{raw}` was parsed as {grammar:?}")]
    #[diagnostic(
        code(E035),
        help("Use a valid SemVer version (such as `1.2.3`) for Cargo and npm packages.")
    )]
    NotSemVer { raw: String, grammar: VersionGrammar },
    #[error("bump requires a PEP 440 version; `{raw}` was parsed as {grammar:?}")]
    #[diagnostic(
        code(E037),
        help("Use a valid PEP 440 version (such as `1.2.3` or `1.2.3b0`) for Python packages.")
    )]
    NotPep440 { raw: String, grammar: VersionGrammar },
    #[error("internal error computing bumped version `{raw}`: {message}")]
    #[diagnostic(
        code(E038),
        help(
            "Check the package's current version and prerelease tag; if both are valid, report this as a Callisto bug."
        )
    )]
    ComputedVersionInvalid { raw: String, message: String },
    #[error("version component overflow while bumping `{raw}`")]
    #[diagnostic(
        code(E039),
        help("A version component exceeded the maximum supported integer; inspect the package's current version in its manifest.")
    )]
    Overflow { raw: String },
}

#[cfg(test)]
mod tests;
