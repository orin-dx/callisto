//! Artifact-byte and GitHub-attestation verification for durable releases.
//!
//! A manifest is only a claim. This module verifies the actual on-disk bytes
//! and asks GitHub to validate the signing certificate against the policy
//! embedded in the immutable release intent before an executor can upload an
//! asset. It intentionally owns no upload side effect.

use std::{
    fs::{self, File},
    path::{Component, Path, PathBuf},
};

use callisto_model::{
    ArtifactDigest, ArtifactManifestEntryV1, ArtifactManifestV1, CommandRunner, GitHubArtifactAttestationV1,
    ReleaseIntentV1,
};

use crate::GraphError;

use super::release::provider::policy::{self, retry_observation, run_observation, Attempt};
use super::release::{programs, timeouts};

/// The sealed file set of every Python publish in `intent`, from the build output in `dir`.
pub fn seal_python_distributions(
    intent: &ReleaseIntentV1,
    dir: &Path,
) -> Result<Vec<callisto_model::DistributionSetV1>, GraphError> {
    let root = canonical_artifact_root(dir)?;
    super::release::provider::seal_distributions(intent, &root)
}

/// The sealed tarball of every npm publish in `intent`: the one file `npm pack` names after the package and version,
/// found in the pack output in `dir`.
pub fn seal_npm_tarballs(
    intent: &ReleaseIntentV1,
    dir: &Path,
) -> Result<Vec<callisto_model::DistributionSetV1>, GraphError> {
    let root = canonical_artifact_root(dir)?;
    let mut sets = Vec::new();
    for (package, rendered) in callisto_model::npm_publishes(intent) {
        let version = callisto_model::Version::parse_for_ecosystem(&rendered, callisto_model::Ecosystem::Npm)
            .expect("an npm publish listed from the intent has a valid npm version");
        let filename = callisto_model::npm_tarball_filename(package.name(), &version);
        let path = root.join(&filename);
        if regular_file(&path).is_err() {
            return Err(GraphError::BuildOutputIncomplete {
                tool: "npm pack",
                package: package.name().to_owned(),
                version,
                missing: "tarball",
            });
        }
        let read_error = |error: std::io::Error| GraphError::ArtifactRead {
            path: path.clone(),
            message: error.to_string(),
        };
        let (digest, byte_length) =
            callisto_model::ArtifactDigest::from_reader(File::open(&path).map_err(read_error)?).map_err(read_error)?;
        sets.push(callisto_model::DistributionSetV1 {
            package: package.clone(),
            version: rendered,
            files: vec![callisto_model::DistributionFileV1 {
                filename,
                digest,
                byte_length,
            }],
        });
    }
    Ok(sets)
}

/// Fails unless `manifest` seals every npm and Python publish of `intent`. The CI executor publishes only sealed files,
/// so a plan whose build job did not seal one stops here, before any effect.
pub fn require_sealed_publishes(
    intent: &ReleaseIntentV1,
    manifest: Option<&ArtifactManifestV1>,
) -> Result<(), GraphError> {
    let sealed = |package: &callisto_model::ReleasePackageId, version: &str| {
        manifest.is_some_and(|manifest| {
            manifest
                .distributions
                .iter()
                .any(|set| set.package == *package && set.version == version)
        })
    };
    for (publishes, missing, ecosystem) in [
        (
            callisto_model::npm_publishes(intent),
            "sealed npm tarball",
            callisto_model::Ecosystem::Npm,
        ),
        (
            callisto_model::python_publishes(intent),
            "sealed Python file set",
            callisto_model::Ecosystem::Pypi,
        ),
    ] {
        for (package, version) in publishes {
            if !sealed(package, &version) {
                return Err(GraphError::BuildOutputIncomplete {
                    tool: "artifact manifest",
                    package: package.name().to_owned(),
                    version: callisto_model::Version::parse_for_ecosystem(&version, ecosystem)
                        .expect("a publish listed from the intent has a valid version"),
                    missing,
                });
            }
        }
    }
    Ok(())
}

/// One verified file of a sealed release.
#[derive(Debug)]
pub(crate) struct SealedFile {
    pub(crate) filename: String,
    pub(crate) path: PathBuf,
    pub(crate) sha256: String,
    pub(crate) byte_length: u64,
}

/// Checks `path` is still a regular file and streams it to check it holds exactly the expected bytes; run at
/// verification and again just before upload.
pub(crate) fn check_artifact_bytes(path: &Path, sha256: &str, byte_length: u64) -> Result<(), GraphError> {
    // Checked before opening: opening a FIFO with no writer blocks.
    regular_file(path)?;
    let (digest, length) = File::open(path)
        .and_then(callisto_model::ArtifactDigest::from_reader)
        .map_err(|error| GraphError::ArtifactRead {
            path: path.to_path_buf(),
            message: error.to_string(),
        })?;
    if digest.as_str() == sha256 && length == byte_length {
        Ok(())
    } else {
        Err(GraphError::ArtifactBytesMismatch {
            path: path.to_path_buf(),
        })
    }
}

/// A manifest whose exact local bytes and GitHub provenance have been checked.
///
/// The constructor is private: callers can obtain this capability only with
/// [`verify_artifact_manifest`]. It borrows the manifest so an executor cannot
/// silently substitute a different manifest after verification.
#[derive(Debug)]
pub struct VerifiedArtifactManifest<'a> {
    manifest: &'a ArtifactManifestV1,
    root: PathBuf,
}

impl<'a> VerifiedArtifactManifest<'a> {
    pub fn manifest(&self) -> &'a ArtifactManifestV1 {
        self.manifest
    }

    /// Test-only pairing of a manifest with a root, for simulators whose
    /// providers issue no real upload and read no local asset bytes.
    #[cfg(test)]
    pub(crate) fn for_tests(manifest: &'a ArtifactManifestV1, root: PathBuf) -> Self {
        Self { manifest, root }
    }

    pub(crate) fn path_for(&self, slot: &callisto_model::ArtifactSlotId) -> Result<PathBuf, GraphError> {
        resolve_asset_path(&self.root, slot.asset_name())
    }

    /// The sealed files of one release, or `None` when the manifest seals none.
    pub(crate) fn sealed_files(
        &self,
        package: &callisto_model::ReleasePackageId,
        version: &callisto_model::Version,
    ) -> Option<Vec<SealedFile>> {
        let rendered = version.render();
        let set = self
            .manifest
            .distributions
            .iter()
            .find(|set| set.package == *package && set.version == rendered)?;
        Some(
            set.files
                .iter()
                .map(|file| SealedFile {
                    filename: file.filename.clone(),
                    path: self.root.join(&file.filename),
                    sha256: file.digest.as_str().to_owned(),
                    byte_length: file.byte_length,
                })
                .collect(),
        )
    }

    /// Returns the already intent-bound manifest entry for `slot`.
    pub(crate) fn entry_for(
        &self,
        slot: &callisto_model::ArtifactSlotId,
    ) -> Result<&callisto_model::ArtifactManifestEntryV1, GraphError> {
        self.manifest
            .entries
            .iter()
            .find(|entry| entry.slot == *slot)
            .ok_or_else(|| GraphError::ReleaseInvariant {
                detail: format!("verified artifact manifest has no entry for `{}`", slot.asset_name()),
            })
    }
}

/// Builds the manifest entry of every artifact slot in `intent` from the files in `root`, a canonical directory.
///
/// # Errors
///
/// Refuses an asset that is not a regular file directly in `root`, or that cannot be read.
pub fn artifact_manifest_entries(
    intent: &ReleaseIntentV1,
    root: &Path,
) -> Result<Vec<ArtifactManifestEntryV1>, GraphError> {
    let mut entries = Vec::with_capacity(intent.artifact_slots().len());
    for slot in intent.artifact_slots() {
        let path = resolve_asset_path(root, slot.asset_name())?;
        let read = |message: String| GraphError::ArtifactRead {
            path: path.clone(),
            message,
        };
        let file = File::open(&path).map_err(|error| read(error.to_string()))?;
        let (digest, byte_length) = ArtifactDigest::from_reader(file).map_err(|error| read(error.to_string()))?;
        entries.push(ArtifactManifestEntryV1 {
            slot: slot.clone(),
            digest: digest.clone(),
            byte_length,
            attestation: GitHubArtifactAttestationV1 {
                repository: slot.attestation_policy.repository.clone(),
                workflow_path: slot.attestation_policy.workflow_path().to_owned(),
                workflow_commit: slot.attestation_policy.workflow_commit.clone(),
                subject_digest: digest,
                source_commit: slot.attestation_policy.workflow_commit.clone(),
            },
        });
    }
    Ok(entries)
}

/// Verifies every manifest entry against the exact artifact directory.
///
/// The artifact directory and every candidate are canonicalized, and symbolic
/// links are rejected, so a manifest asset name cannot escape the supplied
/// build-output directory. Each asset is streamed once for a bounded-memory
/// SHA-256 and size comparison. `gh attestation verify` then validates the
/// repository, workflow path and commit, source commit, and hosted-runner
/// policy declared by the immutable artifact slot.
pub fn verify_artifact_manifest<'a, R: CommandRunner>(
    intent: &ReleaseIntentV1,
    manifest: &'a ArtifactManifestV1,
    artifact_root: &Path,
    runner: &R,
) -> Result<VerifiedArtifactManifest<'a>, GraphError> {
    manifest
        .validate_for_intent(intent)
        .map_err(|source| GraphError::ArtifactManifest { source })?;
    require_sealed_publishes(intent, Some(manifest))?;

    let root = canonical_artifact_root(artifact_root)?;
    for entry in &manifest.entries {
        let path = resolve_asset_path(&root, entry.slot.asset_name())?;
        check_artifact_bytes(&path, entry.digest.as_str(), entry.byte_length)?;
        verify_github_attestation(&path, entry, runner)?;
    }
    for file in manifest.distributions.iter().flat_map(|set| &set.files) {
        let path = resolve_asset_path(&root, &file.filename)?;
        check_artifact_bytes(&path, file.digest.as_str(), file.byte_length)?;
    }
    Ok(VerifiedArtifactManifest { manifest, root })
}

fn canonical_artifact_root(artifact_root: &Path) -> Result<PathBuf, GraphError> {
    let metadata = fs::metadata(artifact_root).map_err(|error| GraphError::ArtifactRead {
        path: artifact_root.to_path_buf(),
        message: error.to_string(),
    })?;
    if !metadata.is_dir() {
        return Err(GraphError::UnsafeArtifactPath {
            path: artifact_root.to_path_buf(),
            reason: "artifact root is not a directory",
        });
    }
    artifact_root.canonicalize().map_err(|error| GraphError::ArtifactRead {
        path: artifact_root.to_path_buf(),
        message: error.to_string(),
    })
}

/// Refuses a symlink or any non-regular file at `path` without following or opening it.
fn regular_file(path: &Path) -> Result<(), GraphError> {
    let file_type = fs::symlink_metadata(path)
        .map_err(|error| GraphError::ArtifactRead {
            path: path.to_path_buf(),
            message: error.to_string(),
        })?
        .file_type();
    if file_type.is_file() {
        return Ok(());
    }
    let reason = if file_type.is_symlink() {
        "symbolic links are not accepted as artifacts"
    } else {
        "artifact is not a regular file"
    };
    Err(GraphError::UnsafeArtifactPath {
        path: path.to_path_buf(),
        reason,
    })
}

fn resolve_asset_path(root: &Path, asset_name: &str) -> Result<PathBuf, GraphError> {
    let relative = Path::new(asset_name);
    if relative.components().count() != 1 || !matches!(relative.components().next(), Some(Component::Normal(_))) {
        return Err(GraphError::UnsafeArtifactPath {
            path: relative.to_path_buf(),
            reason: "asset name is not a single relative file name",
        });
    }
    let candidate = root.join(relative);
    regular_file(&candidate)?;
    let canonical = candidate.canonicalize().map_err(|error| GraphError::ArtifactRead {
        path: candidate.clone(),
        message: error.to_string(),
    })?;
    if !canonical.starts_with(root) {
        return Err(GraphError::UnsafeArtifactPath {
            path: canonical,
            reason: "artifact resolves outside artifact root",
        });
    }
    Ok(canonical)
}

fn verify_github_attestation<R: CommandRunner>(
    path: &Path,
    entry: &callisto_model::ArtifactManifestEntryV1,
    runner: &R,
) -> Result<(), GraphError> {
    let attestation_policy = &entry.slot.attestation_policy;
    let repository_slug = attestation_policy.repository.as_slug();
    let workflow = format!("{repository_slug}/{}", attestation_policy.workflow_path());
    let path_argument = path.to_string_lossy();
    let source_commit = entry.attestation.source_commit.as_str();
    let args = [
        "attestation",
        "verify",
        path_argument.as_ref(),
        "--repo",
        repository_slug.as_str(),
        "--signer-workflow",
        workflow.as_str(),
        "--signer-digest",
        attestation_policy.workflow_commit.as_str(),
        "--source-digest",
        source_commit,
        "--deny-self-hosted-runners",
    ];
    let cwd = path.parent().unwrap_or_else(|| Path::new("."));
    let sleeper = policy::ThreadSleeper;
    let succeeded = retry_observation(&sleeper, || attempt_attestation_verify(runner, &args, cwd))?;
    if succeeded {
        Ok(())
    } else {
        Err(GraphError::ArtifactAttestation {
            path: path.to_path_buf(),
            message: "GitHub attestation verification failed".to_owned(),
        })
    }
}

/// A timed-out `gh attestation verify` is a transient observation, not a hard failure that aborts the release.
fn attempt_attestation_verify<R: CommandRunner>(
    runner: &R,
    args: &[&str],
    cwd: &Path,
) -> Result<Attempt<bool>, GraphError> {
    let observed = match run_observation(runner, programs::GH, args, cwd, timeouts::ATTESTATION_VERIFY, false)? {
        Ok(output) => output,
        Err(_unavailable) => {
            return Ok(Attempt::Transient {
                value: false,
                retry_after: None,
            })
        }
    };
    Ok(Attempt::Settled(observed.success()))
}

#[cfg(test)]
mod tests;
