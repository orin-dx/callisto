//! Manifest reading and MatrixReport assembly for `callisto matrix`.
//! Private helpers only -- the public entry point is
//! `crate::commands::matrix::matrix`.

/// Per-triple CI scheduling attributes from `crate::napi::TARGETS`; `None` for an unrecognised triple, which callers
/// must route to the unrecognised-triple diagnostic, never a silent default.
pub(crate) fn triple_host_runner_use_cross(triple: &str) -> Option<(&'static str, bool)> {
    let t = crate::napi::TARGETS.iter().find(|t| t.triple == triple)?;
    Some((t.host_runner, t.use_cross))
}

/// ArtifactName embeds the package's own (already workspace-unique)
/// name alongside platform/arch/abi, mirroring napi-rs's own
/// published-package and recommended-CI-artifact convention
/// (`<name>-<platform>-<arch>[-<abi>]`, e.g. `addon-darwin-arm64`,
/// `addon-linux-x64-gnu`) rather than the raw Rust target triple -- so two
/// packages sharing a triple never collide once fed through
/// `unique_by(.artifactName)` in `.github/actions/callisto-action/action.yml`.
/// `package_name` is sanitized first: `/` is one of
/// `actions/upload-artifact`'s forbidden artifact-name characters, and an
/// npm scoped package name (e.g. `@scope/addon`) carries one -- napi-rs's
/// own published *npm registry* package name may legitimately contain `/`
/// (e.g. `@scope/addon-darwin-arm64`), but this CI-internal artifact name
/// is a different namespace with its own, stricter constraint.
pub(crate) fn artifact_name_for_package_platform(
    package_name: &str,
    platform: &str,
    arch: &str,
    abi: Option<&str>,
) -> String {
    let package_name = package_name.replace('/', "-");
    match abi {
        Some(abi) => format!("{package_name}-{platform}-{arch}-{abi}"),
        None => format!("{package_name}-{platform}-{arch}"),
    }
}

use std::path::Path;

use callisto_model::{ManifestError, ManifestFormat, ManifestRole, PlatformTarget};

use crate::error::GraphError;
use crate::napi::triple_to_role;

/// Result of reading the `napi.targets` field from a package.json. Distinct
/// from `Option<Vec<String>>` so present-but-empty vs absent is a
/// type-level distinction, not a magic-empty-vec convention.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NapiTargetsField {
    Absent,
    Present(Vec<String>),
}

/// Reads and parses `pkg_json_path` as JSON, if it exists. `Ok(None)` when
/// the file is absent -- not every package has a `package.json`.
///
/// Callers needing more than one field out of the same `package.json` (e.g.
/// both `napi.targets` and `engines.node`, see `build_matrix_report`) must
/// call this once and pass the resulting `Value` to each field-extraction
/// function (`read_napi_targets`, `read_engines_node`) rather than letting
/// each one independently re-read and re-parse the file from disk.
pub(crate) fn parse_package_json(pkg_json_path: &Path) -> Result<Option<serde_json::Value>, GraphError> {
    let Some(content) = callisto_model::strict_fs::read_optional(pkg_json_path).map_err(|e| {
        GraphError::Manifest(ManifestError::Read {
            path: pkg_json_path.to_path_buf(),
            message: e.to_string(),
        })
    })?
    else {
        return Ok(None);
    };
    let val: serde_json::Value = serde_json::from_str(callisto_model::strict_fs::strip_bom(&content)).map_err(|e| {
        GraphError::Manifest(ManifestError::Parse {
            path: pkg_json_path.to_path_buf(),
            format: ManifestFormat::PackageJson,
            message: e.to_string(),
        })
    })?;
    Ok(Some(val))
}

/// Extracts `napi.targets` from an already-parsed `package.json` value (see
/// `parse_package_json`). A missing `napi` key or missing `napi.targets` key
/// is `Absent` (no platformTargets entry). A present `napi.targets`
/// that is not a JSON array of strings is a hard error -- strict
/// policy, propagating `callisto_manifests::read_napi_targets`'s error
/// as-is; unlike `NapiTargetsIndex::load`, which `.ok()`s the same shared
/// reader to silently drop non-array values instead.
pub(crate) fn read_napi_targets(pkg_json_path: &Path, val: &serde_json::Value) -> Result<NapiTargetsField, GraphError> {
    match callisto_manifests::read_napi_targets(pkg_json_path, val).map_err(GraphError::Manifest)? {
        Some(triples) => Ok(NapiTargetsField::Present(triples)),
        None => Ok(NapiTargetsField::Absent),
    }
}

/// Builds a PlatformTarget for `triple`, combining `triple_to_role`'s
/// platform/arch/abi with this module's hostRunner/useCross/artifactName
/// table. Returns `None` when `triple` is not recognised by either --
/// callers must route that case to an UnrecognisedPlatformTriple diagnostic
/// rather than treating it as an error.
pub(crate) fn build_platform_target(triple: &str, package_dir: &str, package_name: &str) -> Option<PlatformTarget> {
    let ManifestRole::Platform { platform, arch, abi } = triple_to_role(triple)? else {
        return None;
    };
    let (host_runner, use_cross) = triple_host_runner_use_cross(triple)?;
    let artifact_name = artifact_name_for_package_platform(package_name, &platform, &arch, abi.as_deref());
    Some(PlatformTarget {
        triple: triple.to_string(),
        platform,
        arch,
        abi,
        host_runner: host_runner.to_string(),
        use_cross,
        artifact_name,
        package_dir: package_dir.to_string(),
        package_name: package_name.to_string(),
        manifest_path: None,
    })
}

/// Reads and parses `pyproject_path` as TOML, if it exists. `Ok(None)` when
/// the file is absent -- not every package has a `pyproject.toml`.
///
/// Callers needing more than one field out of the same `pyproject.toml`
/// (e.g. both `[tool.maturin].targets` and `requires-python`, see
/// `build_matrix_report`) must call this once and pass the resulting
/// `Value` to each field-extraction function (`read_maturin_targets`,
/// `read_requires_python`) rather than letting each one independently
/// re-read and re-parse the file from disk.
pub(crate) fn parse_pyproject_toml(pyproject_path: &Path) -> Result<Option<toml::Value>, GraphError> {
    let Some(content) = callisto_model::strict_fs::read_optional(pyproject_path).map_err(|e| {
        GraphError::Manifest(ManifestError::Read {
            path: pyproject_path.to_path_buf(),
            message: e.to_string(),
        })
    })?
    else {
        return Ok(None);
    };
    let val = toml::from_str::<toml::Value>(callisto_model::strict_fs::strip_bom(&content)).map_err(
        |e: toml::de::Error| {
            GraphError::Manifest(ManifestError::Parse {
                path: pyproject_path.to_path_buf(),
                format: ManifestFormat::PyprojectToml,
                message: e.to_string(),
            })
        },
    )?;
    Ok(Some(val))
}

/// Extracts `[tool.maturin].targets` from an already-parsed `pyproject.toml`
/// value (see `parse_pyproject_toml`). Returns `Ok(None)` when the table or
/// field is absent (no platformTargets entry). A present value that
/// is not a TOML array of strings is a hard error.
pub(crate) fn read_maturin_targets(
    pyproject_path: &Path,
    val: &toml::Value,
) -> Result<Option<Vec<String>>, GraphError> {
    let Some(targets) = val
        .get("tool")
        .and_then(|t| t.get("maturin"))
        .and_then(|m| m.get("targets"))
    else {
        return Ok(None);
    };

    let arr = targets.as_array().ok_or_else(|| {
        GraphError::Manifest(ManifestError::Parse {
            path: pyproject_path.to_path_buf(),
            format: ManifestFormat::PyprojectToml,
            message: "[tool.maturin].targets must be an array of strings".to_string(),
        })
    })?;

    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item.as_str().ok_or_else(|| {
            GraphError::Manifest(ManifestError::Parse {
                path: pyproject_path.to_path_buf(),
                format: ManifestFormat::PyprojectToml,
                message: "[tool.maturin].targets entries must all be strings".to_string(),
            })
        })?;
        out.push(s.to_string());
    }
    Ok(Some(out))
}

/// Extracts `engines.node` as a raw string from an already-parsed
/// `package.json` value (see `parse_package_json`). `Ok(None)` when absent;
/// `Err` when present but not a JSON string.
pub(crate) fn read_engines_node(pkg_json_path: &Path, val: &serde_json::Value) -> Result<Option<String>, GraphError> {
    let Some(node) = val.get("engines").and_then(|e| e.get("node")) else {
        return Ok(None);
    };
    let s = node.as_str().ok_or_else(|| {
        GraphError::Manifest(ManifestError::Parse {
            path: pkg_json_path.to_path_buf(),
            format: ManifestFormat::PackageJson,
            message: "engines.node must be a string".to_string(),
        })
    })?;
    Ok(Some(s.to_string()))
}

/// Extracts `requires-python` as a raw string from an already-parsed
/// `pyproject.toml` value (see `parse_pyproject_toml`). `Ok(None)` when
/// absent; `Err` when present but not a TOML string.
pub(crate) fn read_requires_python(pyproject_path: &Path, val: &toml::Value) -> Result<Option<String>, GraphError> {
    let Some(rp) = val.get("project").and_then(|p| p.get("requires-python")) else {
        return Ok(None);
    };
    let s = rp.as_str().ok_or_else(|| {
        GraphError::Manifest(ManifestError::Parse {
            path: pyproject_path.to_path_buf(),
            format: ManifestFormat::PyprojectToml,
            message: "requires-python must be a string".to_string(),
        })
    })?;
    Ok(Some(s.to_string()))
}

use callisto_model::{PackageId, PlatformTargetKind};

/// Reads napi.targets and [tool.maturin].targets from `package_dir_abs`
/// (the package's on-disk directory) and determines which single source (if
/// any) declares platform targets.
///
/// `pkg_json_val`/`pyproject_val` are the package's already-parsed manifest
/// values (see `parse_package_json`/`parse_pyproject_toml`), `None` when the
/// corresponding file doesn't exist -- shared with `assemble_runtime_versions`
/// so `build_matrix_report` parses each file at most once per package.
///
/// - Neither declared: `Ok(None)`.
/// - Both declared: `Err(GraphError::ConflictingPlatformTargetSources)`.
/// - Exactly one declared (even as an explicitly empty array):
///   `Ok(Some((kind, source, triples)))`.
pub(crate) fn select_platform_target_source(
    package_dir_abs: &Path,
    package_id: &PackageId,
    pkg_json_val: Option<&serde_json::Value>,
    pyproject_val: Option<&toml::Value>,
) -> Result<Option<(PlatformTargetKind, String, Vec<String>)>, GraphError> {
    let napi_path = package_dir_abs.join("package.json");
    let napi_field = match pkg_json_val {
        Some(val) => read_napi_targets(&napi_path, val)?,
        None => NapiTargetsField::Absent,
    };

    let maturin_path = package_dir_abs.join("pyproject.toml");
    let maturin_targets = match pyproject_val {
        Some(val) => read_maturin_targets(&maturin_path, val)?,
        None => None,
    };

    match (napi_field, maturin_targets) {
        (NapiTargetsField::Present(_), Some(_)) => Err(GraphError::ConflictingPlatformTargetSources {
            package: package_id.clone(),
            napi_source: "napi.targets",
            maturin_source: "[tool.maturin].targets",
        }),
        (NapiTargetsField::Present(triples), None) => {
            Ok(Some((PlatformTargetKind::Napi, "napi.targets".to_string(), triples)))
        }
        (NapiTargetsField::Absent, Some(triples)) => Ok(Some((
            PlatformTargetKind::Maturin,
            "[tool.maturin].targets".to_string(),
            triples,
        ))),
        (NapiTargetsField::Absent, None) => Ok(None),
    }
}

use callisto_model::{Diagnostic, DiagnosticCode, DiagnosticSeverity, PlatformTargetGroup};

/// Calls `select_platform_target_source` and, when a source is present,
/// builds a PlatformTarget for every declared triple,
/// excluding any triple `build_platform_target` does not recognise and
/// pushing an `UnrecognisedPlatformTriple` warning Diagnostic for each one
/// instead. `group.targets` is sorted ascending by triple string
/// before returning.
pub(crate) fn assemble_platform_target_group(
    package_dir_abs: &Path,
    package_dir_rel: &str,
    package_name: &str,
    package_id: &PackageId,
    pkg_json_val: Option<&serde_json::Value>,
    pyproject_val: Option<&toml::Value>,
) -> Result<(Option<PlatformTargetGroup>, Vec<Diagnostic>), GraphError> {
    let Some((kind, source, triples)) =
        select_platform_target_source(package_dir_abs, package_id, pkg_json_val, pyproject_val)?
    else {
        return Ok((None, Vec::new()));
    };

    let mut targets = Vec::new();
    let mut diagnostics = Vec::new();
    let mut seen_triples = std::collections::BTreeSet::new();
    for triple in &triples {
        if !seen_triples.insert(triple.as_str()) {
            diagnostics.push(Diagnostic {
                code: DiagnosticCode::DuplicatePlatformTriple,
                severity: DiagnosticSeverity::Warning,
                message: format!(
                    "package `{package_name}` declares duplicate platform triple `{triple}` in `{source}`; only the first occurrence is used"
                ),
                package: Some(package_id.clone()),
                path: None,
                escalated_by: None,
                governed_by: None,
            });
            continue;
        }
        match build_platform_target(triple, package_dir_rel, package_name) {
            Some(t) => targets.push(t),
            None => diagnostics.push(Diagnostic {
                code: DiagnosticCode::UnrecognisedPlatformTriple,
                severity: DiagnosticSeverity::Warning,
                message: format!(
                    "package `{package_name}` declares unrecognised platform triple `{triple}` in `{source}`"
                ),
                package: Some(package_id.clone()),
                path: None,
                escalated_by: None,
                governed_by: None,
            }),
        }
    }
    targets.sort_by(|a, b| a.triple.cmp(&b.triple));

    Ok((Some(PlatformTargetGroup { kind, source, targets }), diagnostics))
}

use std::collections::BTreeMap;
use std::path::PathBuf;

use callisto_model::{MatrixReport, RuntimeEcosystem, RuntimeVersionEntry};

/// One registered package's identity and on-disk location, adapted from a
/// real `Workspace` by `crate::commands::matrix::matrix` (or built directly
/// by tests).
pub(crate) struct MatrixPackageInput {
    pub id: PackageId,
    /// Absolute path to the package's directory (used for manifest reads).
    pub dir_abs: PathBuf,
    /// Workspace-root-relative path string, stored verbatim on each
    /// PlatformTarget.package_dir.
    pub dir_rel: String,
    pub name: String,
}

/// A workspace napi-rs addon crate (see `Manifest::napi_lib_name`).
pub(crate) struct NapiCrate {
    pub lib_name: String,
    /// Workspace-root-relative `Cargo.toml`.
    pub manifest_path: String,
}

/// The `--manifest-path` a napi package's build needs; `None` when its own directory holds its addon crate.
pub(crate) fn napi_manifest_path(
    pkg: &MatrixPackageInput,
    pkg_json: &serde_json::Value,
    crates: &[NapiCrate],
) -> Result<Option<String>, GraphError> {
    let in_package_dir =
        |candidate: &&NapiCrate| Path::new(&candidate.manifest_path).parent() == Some(Path::new(&pkg.dir_rel));
    if crates.iter().any(|candidate| in_package_dir(&candidate)) {
        return Ok(None);
    }
    let binary_name = callisto_manifests::napi_binary_name(pkg_json);
    let matches: Vec<&NapiCrate> = crates
        .iter()
        .filter(|candidate| candidate.lib_name == binary_name)
        .collect();
    if let [only] = matches.as_slice() {
        return Ok(Some(only.manifest_path.clone()));
    }
    let listed: Vec<&NapiCrate> = if matches.is_empty() {
        crates.iter().collect()
    } else {
        matches
    };
    Err(GraphError::NapiCrateUnresolved {
        package: pkg.id.clone(),
        binary_name,
        candidates: listed
            .iter()
            .map(|candidate| format!("{} (lib `{}`)", candidate.manifest_path, candidate.lib_name))
            .collect(),
    })
}

/// Reads engines.node (npm) and requires-python (python) from
/// `package_dir_abs`'s already-parsed manifest values, in that order, so
/// callers preserve the npm-before-python ordering without
/// a separate sort step. `pkg_json_val`/`pyproject_val` are shared with
/// `assemble_platform_target_group` (see `select_platform_target_source`'s
/// doc comment) so `build_matrix_report` parses each file at most once per
/// package.
pub(crate) fn assemble_runtime_versions(
    package_dir_abs: &Path,
    pkg_json_val: Option<&serde_json::Value>,
    pyproject_val: Option<&toml::Value>,
) -> Result<Vec<RuntimeVersionEntry>, GraphError> {
    let mut entries = Vec::new();

    let pkg_json = package_dir_abs.join("package.json");
    if let Some(val) = pkg_json_val
        && let Some(range) = read_engines_node(&pkg_json, val)?
    {
        entries.push(RuntimeVersionEntry {
            ecosystem: RuntimeEcosystem::Npm,
            field: "engines.node".to_string(),
            range,
        });
    }

    let pyproject = package_dir_abs.join("pyproject.toml");
    if let Some(val) = pyproject_val
        && let Some(range) = read_requires_python(&pyproject, val)?
    {
        entries.push(RuntimeVersionEntry {
            ecosystem: RuntimeEcosystem::Python,
            field: "requires-python".to_string(),
            range,
        });
    }

    Ok(entries)
}

/// Assembles the full MatrixReport for `packages`. Map keys are each package's `ecosystem/name` id (the BTreeMap
/// ordering comes from this for free) so a Cargo package and an npm package sharing a name (the common napi split
/// layout) never collide on the same map entry; a package contributes no platformTargets entry when it declares neither
/// napi.targets nor [tool.maturin].targets, and no runtimeVersions entry when
/// it declares neither engines.node nor requires-python.
///
/// Each package's `package.json`/`pyproject.toml` is read and parsed at most
/// once here and the resulting value shared between the platform-target and
/// runtime-version extraction paths, instead of each independently
/// re-reading and re-parsing the same file from disk.
pub(crate) fn build_matrix_report(
    packages: &[MatrixPackageInput],
    napi_crates: Option<&[NapiCrate]>,
) -> Result<MatrixReport, GraphError> {
    let mut platform_targets = BTreeMap::new();
    let mut runtime_versions = BTreeMap::new();
    let mut diagnostics = Vec::new();

    for pkg in packages {
        let pkg_json_val = parse_package_json(&pkg.dir_abs.join("package.json"))?;
        let pyproject_val = parse_pyproject_toml(&pkg.dir_abs.join("pyproject.toml"))?;

        let (group, diags) = assemble_platform_target_group(
            &pkg.dir_abs,
            &pkg.dir_rel,
            &pkg.name,
            &pkg.id,
            pkg_json_val.as_ref(),
            pyproject_val.as_ref(),
        )?;
        if let Some(mut group) = group {
            if let (PlatformTargetKind::Napi, Some(pkg_json), Some(napi_crates), false) =
                (group.kind, pkg_json_val.as_ref(), napi_crates, group.targets.is_empty())
            {
                let manifest_path = napi_manifest_path(pkg, pkg_json, napi_crates)?;
                for target in &mut group.targets {
                    target.manifest_path = manifest_path.clone();
                }
            }
            platform_targets.insert(pkg.id.display_name(), group);
        }
        diagnostics.extend(diags);

        let rv = assemble_runtime_versions(&pkg.dir_abs, pkg_json_val.as_ref(), pyproject_val.as_ref())?;
        if !rv.is_empty() {
            runtime_versions.insert(pkg.id.display_name(), rv);
        }
    }

    Ok(MatrixReport {
        schema_version: callisto_model::PACKAGE_REPORT_SCHEMA_VERSION,
        platform_targets,
        runtime_versions,
        diagnostics,
    })
}

/// One configured `[[release.artifact]]` cargo binary, resolved to its package.
pub(crate) struct ReleaseArtifactInput {
    pub id: PackageId,
    pub name: String,
    /// Workspace-root-relative package directory.
    pub dir_rel: String,
    pub target: String,
    pub asset_name: String,
}

/// Adds one `cargo` group per package from its `[[release.artifact]]` entries;
/// each target's `artifactName` is the slot's configured asset name.
pub(crate) fn add_release_artifact_groups(
    report: &mut MatrixReport,
    artifacts: &[ReleaseArtifactInput],
) -> Result<(), GraphError> {
    const SOURCE: &str = "[[release.artifact]]";
    for artifact in artifacts {
        let group = report
            .platform_targets
            .entry(artifact.id.display_name())
            .or_insert_with(|| PlatformTargetGroup {
                kind: PlatformTargetKind::Cargo,
                source: SOURCE.to_owned(),
                targets: Vec::new(),
            });
        if group.kind != PlatformTargetKind::Cargo {
            return Err(GraphError::PlatformTargetsWithReleaseArtifacts {
                package: artifact.id.clone(),
                source_field: group.source.clone(),
            });
        }
        match build_platform_target(&artifact.target, &artifact.dir_rel, &artifact.name) {
            Some(mut target) => {
                target.artifact_name = artifact.asset_name.clone();
                group.targets.push(target);
            }
            None => report.diagnostics.push(Diagnostic {
                code: DiagnosticCode::UnrecognisedPlatformTriple,
                severity: DiagnosticSeverity::Warning,
                message: format!(
                    "package `{}` declares unrecognised platform triple `{}` in `{SOURCE}`",
                    artifact.name, artifact.target
                ),
                package: Some(artifact.id.clone()),
                path: None,
                escalated_by: None,
                governed_by: None,
            }),
        }
        group.targets.sort_by(|a, b| {
            a.triple
                .cmp(&b.triple)
                .then_with(|| a.artifact_name.cmp(&b.artifact_name))
        });
    }
    report
        .platform_targets
        .retain(|_, group| !group.targets.is_empty() || group.kind != PlatformTargetKind::Cargo);
    Ok(())
}

#[cfg(test)]
mod tests;
