use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use callisto_model::{Diagnostic, DiagnosticCode, DiagnosticSeverity, ManifestRole, StrictFlag};

use crate::config::groups::GroupMember;
use crate::config::{GroupDef, GroupTable};

#[derive(Clone, Debug, Default)]
pub struct NapiTargetsIndex {
    declared: BTreeMap<callisto_model::GroupName, Vec<String>>,
}

impl NapiTargetsIndex {
    /// Reads each fixed group's `napi.targets` from its main package's own `package.json`, found through the graph.
    pub fn load(
        groups: &GroupTable,
        root: &Path,
        graph: &impl crate::resolver::DependencyResolver,
    ) -> Result<Self, callisto_model::ManifestError> {
        let mut declared = BTreeMap::new();
        for g in groups.fixed.values() {
            // Find the first Package member — it is the napi main package.
            let main_id = g.members.iter().find_map(|m| match m {
                GroupMember::Package(id) => Some(id),
                _ => None,
            });
            let Some(main_id) = main_id else {
                continue;
            };

            // The package's own npm manifest, wherever its directory is: a name says nothing about the path. A
            // package with no npm manifest in the graph (one that would not parse) is read from its own directory.
            let Some(package) = graph.packages().find(|package| &package.id == main_id) else {
                continue;
            };
            let manifest = package
                .canonical_manifests()
                .find(|decl| decl.ecosystem() == callisto_model::Ecosystem::Npm)
                .map(|decl| decl.path.clone())
                .or_else(|| {
                    let dir = package.canonical_manifests().next()?.path.parent()?.to_path_buf();
                    Some(dir.join("package.json"))
                });
            let Some(manifest) = manifest else {
                continue;
            };
            let pkg_json_path = root.join(&manifest);
            let content = callisto_model::strict_fs::read_optional(&pkg_json_path).map_err(|e| {
                callisto_model::ManifestError::Read {
                    path: pkg_json_path.clone(),
                    message: e.to_string(),
                }
            })?;
            // Group has no napi package.json — skip, not an error.
            let Some(content) = content else {
                continue;
            };

            let text = content.strip_prefix('\u{FEFF}').unwrap_or(&content);
            let val: serde_json::Value =
                serde_json::from_str(text).map_err(|e| callisto_model::ManifestError::Parse {
                    path: pkg_json_path.clone(),
                    format: callisto_model::ManifestFormat::PackageJson,
                    message: e.to_string(),
                })?;

            // Lenient: a malformed `napi.targets` counts as absent, unlike matrix::read_napi_targets which propagates the error.
            if let Some(triples) = callisto_manifests::read_napi_targets(&pkg_json_path, &val)
                .ok()
                .flatten()
            {
                declared.insert(g.name.clone(), triples);
            }
        }
        Ok(NapiTargetsIndex { declared })
    }

    pub fn declared_for(&self, group: &callisto_model::GroupName) -> Option<&[String]> {
        self.declared.get(group).map(|v| v.as_slice())
    }
}

pub fn napi_drift(group: &GroupDef, declared: &[String], root: &Path) -> Vec<Diagnostic> {
    use crate::config::groups::GroupMemberKind;

    let declared_triples: BTreeSet<String> = declared.iter().map(|s| s.trim().to_string()).collect();

    let member_triples: BTreeSet<String> = group
        .members(GroupMemberKind::PlatformManifest)
        .filter_map(|m| match m {
            GroupMember::PlatformManifest { role, .. } => role_to_triple(role),
            _ => None,
        })
        .collect();

    let mut diagnostics = Vec::new();

    // Declared in napi.targets but no corresponding group member.
    for t in declared_triples.difference(&member_triples) {
        diagnostics.push(Diagnostic {
            code: DiagnosticCode::NapiTargetAddedNotInMembers,
            severity: DiagnosticSeverity::Warning,
            message: format!(
                "`napi.targets` declares `{t}`, which is not in fixed group `{}`'s members; add it to the group's members in callisto.toml",
                group.name
            ),
            package: None,
            path: None,
            governed_by: None,
            escalated_by: Some(StrictFlag::Strict),
        });
    }

    // Present in group members but removed from napi.targets — only warn if
    // the physical manifest file still exists on disk.
    for t in member_triples.difference(&declared_triples) {
        // Find the PlatformManifest whose triple matches t.
        let manifest_path = group.members(GroupMemberKind::PlatformManifest).find_map(|m| match m {
            GroupMember::PlatformManifest { role, path, .. } => {
                if role_to_triple(role).as_deref() == Some(t.as_str()) {
                    Some(root.join(path))
                } else {
                    None
                }
            }
            _ => None,
        });

        if let Some(abs_path) = manifest_path
            && abs_path.exists()
        {
            diagnostics.push(Diagnostic {
                    code: DiagnosticCode::NapiTargetRemovedStillOnDisk,
                    severity: DiagnosticSeverity::Warning,
                    message: format!(
                        "fixed group `{}` member `{t}` is no longer in `napi.targets` but its manifest still exists on disk; remove it from the group's members in callisto.toml, or restore the target",
                        group.name
                    ),
                    package: None,
                    path: Some(abs_path),
                    governed_by: None,
                    escalated_by: Some(StrictFlag::Strict),
                });
        }
    }

    diagnostics
}

/// One napi-rs target triple with its platform naming and CI scheduling attributes.
pub(crate) struct Target {
    pub triple: &'static str,
    pub platform: &'static str,
    pub arch: &'static str,
    pub abi: Option<&'static str>,
    pub host_runner: &'static str,
    pub use_cross: bool,
}

/// The one table of recognised target triples; every lookup derives from it.
pub(crate) const TARGETS: &[Target] = &[
    Target {
        triple: "aarch64-apple-darwin",
        platform: "darwin",
        arch: "arm64",
        abi: None,
        host_runner: "macos-15-intel",
        use_cross: false,
    },
    Target {
        triple: "x86_64-apple-darwin",
        platform: "darwin",
        arch: "x64",
        abi: None,
        host_runner: "macos-15-intel",
        use_cross: false,
    },
    Target {
        triple: "x86_64-unknown-linux-gnu",
        platform: "linux",
        arch: "x64",
        abi: Some("gnu"),
        host_runner: "ubuntu-latest",
        use_cross: false,
    },
    Target {
        triple: "x86_64-unknown-linux-musl",
        platform: "linux",
        arch: "x64",
        abi: Some("musl"),
        host_runner: "ubuntu-latest",
        use_cross: true,
    },
    Target {
        triple: "aarch64-unknown-linux-gnu",
        platform: "linux",
        arch: "arm64",
        abi: Some("gnu"),
        host_runner: "ubuntu-latest",
        use_cross: true,
    },
    Target {
        triple: "aarch64-unknown-linux-musl",
        platform: "linux",
        arch: "arm64",
        abi: Some("musl"),
        host_runner: "ubuntu-latest",
        use_cross: true,
    },
    Target {
        triple: "x86_64-pc-windows-msvc",
        platform: "win32",
        arch: "x64",
        abi: None,
        host_runner: "windows-latest",
        use_cross: false,
    },
    Target {
        triple: "i686-pc-windows-msvc",
        platform: "win32",
        arch: "ia32",
        abi: None,
        host_runner: "windows-latest",
        use_cross: false,
    },
    Target {
        triple: "aarch64-pc-windows-msvc",
        platform: "win32",
        arch: "arm64",
        abi: None,
        host_runner: "windows-latest",
        use_cross: false,
    },
    Target {
        triple: "armv7-unknown-linux-gnueabihf",
        platform: "linux",
        arch: "arm",
        abi: Some("gnueabihf"),
        host_runner: "ubuntu-latest",
        use_cross: true,
    },
    Target {
        triple: "x86_64-unknown-freebsd",
        platform: "freebsd",
        arch: "x64",
        abi: None,
        host_runner: "ubuntu-latest",
        use_cross: true,
    },
    Target {
        triple: "aarch64-linux-android",
        platform: "android",
        arch: "arm64",
        abi: None,
        host_runner: "ubuntu-latest",
        use_cross: true,
    },
    Target {
        triple: "armv7-linux-androideabi",
        platform: "android",
        arch: "arm",
        abi: None,
        host_runner: "ubuntu-latest",
        use_cross: true,
    },
    Target {
        triple: "riscv64gc-unknown-linux-gnu",
        platform: "linux",
        arch: "riscv64",
        abi: Some("gnu"),
        host_runner: "ubuntu-latest",
        use_cross: true,
    },
    Target {
        triple: "powerpc64le-unknown-linux-gnu",
        platform: "linux",
        arch: "ppc64",
        abi: Some("gnu"),
        host_runner: "ubuntu-latest",
        use_cross: true,
    },
    Target {
        triple: "s390x-unknown-linux-gnu",
        platform: "linux",
        arch: "s390x",
        abi: Some("gnu"),
        host_runner: "ubuntu-latest",
        use_cross: true,
    },
    Target {
        triple: "wasm32-wasip1",
        platform: "wasi",
        arch: "wasm32",
        abi: None,
        host_runner: "ubuntu-latest",
        use_cross: false,
    },
    Target {
        triple: "wasm32-unknown-unknown",
        platform: "unknown",
        arch: "wasm32",
        abi: None,
        host_runner: "ubuntu-latest",
        use_cross: false,
    },
];

/// Maps a napi-rs target triple to a `ManifestRole::Platform` describing its
/// platform, architecture, and (for Linux) ABI.
///
/// Returns `None` for any triple not in `TARGETS`.
pub fn triple_to_role(triple: &str) -> Option<ManifestRole> {
    let t = TARGETS.iter().find(|t| t.triple == triple)?;
    Some(ManifestRole::Platform {
        platform: t.platform.to_string(),
        arch: t.arch.to_string(),
        abi: t.abi.map(str::to_string),
    })
}

/// Reverse of `triple_to_role`: maps a `ManifestRole::Platform` back to the
/// canonical napi-rs target triple. Returns `None` for roles not in the table
/// (including `Canonical` roles).
pub fn role_to_triple(role: &ManifestRole) -> Option<String> {
    let ManifestRole::Platform { platform, arch, abi } = role else {
        return None;
    };
    TARGETS
        .iter()
        .find(|t| t.platform == platform && t.arch == arch && t.abi == abi.as_deref())
        .map(|t| t.triple.to_string())
}

#[cfg(test)]
mod tests;
