//! The facts a release PR (or any other release-notes surface) renders: what bumps, what changed and what needs a
//! reviewer's attention. Surfaces turn this into text; nothing here knows about Markdown layout.

use std::collections::HashMap;

use callisto_model::{BumpReason, Ecosystem, ManifestFormat, PackageId, Severity, Version, VersionGrammar};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use crate::changed::{changed_source_files_of_uncovered, uncovered_changes, DEFAULT_IGNORED_PATHS};
use crate::changelog::markdown::{extract_markers, MarkerKind};
use crate::changelog::ChangeSource;
use crate::commands::LocalReleasePlan;
use crate::error::GraphError;
use crate::plan::{PlannedBump, VersionPlan, VersionWriteTarget};

pub const RELEASE_PREVIEW_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FindingId {
    MajorBump,
    #[serde(rename = "pre-1.0-minor")]
    PreOneMinor,
    Compatible,
    ReleaseBlocked,
    BreakingMarker,
    ActionRequired,
    BreakingBumpMismatch,
    ChangedNotReleasing,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleasePreview {
    pub schema_version: u32,
    /// Highest severity first, ties in plan order.
    pub packages: Vec<PackageRelease>,
    /// Highest severity first, ties in first-seen order.
    pub changes: Vec<Change>,
    /// Packages released only because their group moved, with no entry of their own.
    pub bystanders: Vec<String>,
    pub findings: Vec<Finding>,
    /// Where merging will publish each package. Filled in after versioning, from the versioned tree, so a preview
    /// written by `version --emit-preview` has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publish: Option<PublishOutlook>,
    /// Packages whose source changed since their last tag and that this release leaves out. Filled by `version`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreleased: Vec<UnreleasedChange>,
}

/// What planning the release of the versioned tree says, without publishing anything.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum PublishOutlook {
    Planned {
        releases: Vec<PublishTargets>,
        /// Conditions that do not stop the release but change what it does, such as unbound tags.
        notes: Vec<String>,
        /// Bumped packages with no publish target (private ones): versioned with their group, published nowhere.
        #[serde(rename = "versionedOnly", default, skip_serializing_if = "Vec::is_empty")]
        versioned_only: Vec<String>,
    },
    /// The same planning step the release workflow runs refused; merging would fail the same way.
    Blocked { code: Option<String>, message: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishTargets {
    pub package: String,
    pub version: String,
    /// User-facing registry names, in publish order.
    pub registries: Vec<String>,
    pub tag: bool,
    pub github_release: bool,
    pub artifacts: usize,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageRelease {
    pub name: String,
    /// The qualified release identity (`cargo/name`), which `release --package` takes. `None` when the ecosystem
    /// could not be determined.
    #[serde(default)]
    pub release_id: Option<String>,
    pub ecosystem: String,
    pub from: String,
    pub to: String,
    pub severity: Severity,
    /// The bump's trigger.
    pub reason: Option<BumpReason<String>>,
}

/// One underlying change, merged across every package it bumps.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub kind: ChangeKind,
    /// `(package, this entry's own severity)`, not the package's post-cascade severity.
    pub members: Vec<ChangeMember>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeMember {
    pub package: String,
    pub severity: Severity,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ChangeKind {
    Changeset {
        filename: String,
        summary: String,
        /// The pull request that added the changeset, when the history names one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pr: Option<u64>,
    },
    Commit {
        subject: String,
        sha: String,
        short_sha: String,
    },
    PeerEscalation {
        dependency: String,
        to: String,
    },
    DependencyUpdate {
        dependency: String,
        to: String,
    },
    /// A package with no renderable changelog entries, described by why it bumps. Never merged across packages.
    Fallback {
        reason: Option<BumpReason<String>>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FindingLevel {
    /// Merging would fail the release.
    Stop,
    /// The reviewer should read this before merging.
    Pause,
    Info,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub id: FindingId,
    pub level: FindingLevel,
    pub message: String,
    /// The packages the finding is about, when it is about some.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packages: Vec<String>,
}

/// A package with source changes since its last release tag that this release does not include.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnreleasedChange {
    pub package: String,
    pub files: usize,
}

#[derive(Deserialize)]
struct SchemaVersionProbe {
    #[serde(rename = "schemaVersion")]
    schema_version: u32,
}

impl ReleasePreview {
    /// Reads a preview written by [`ReleasePreview`]'s `Serialize`, refusing one from another schema version.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let probe: SchemaVersionProbe = serde_json::from_str(text).map_err(|error| error.to_string())?;
        if probe.schema_version != RELEASE_PREVIEW_SCHEMA_VERSION {
            return Err(format!(
                "schemaVersion {} is not the supported {RELEASE_PREVIEW_SCHEMA_VERSION}",
                probe.schema_version
            ));
        }
        let preview: Self = serde_json::from_str(text).map_err(|error| error.to_string())?;
        let reasons = preview
            .packages
            .iter()
            .map(|package| &package.reason)
            .chain(preview.changes.iter().filter_map(|change| match &change.kind {
                ChangeKind::Fallback { reason } => Some(reason),
                ChangeKind::Changeset { .. }
                | ChangeKind::Commit { .. }
                | ChangeKind::PeerEscalation { .. }
                | ChangeKind::DependencyUpdate { .. } => None,
            }));
        for reason in reasons {
            if let Some(BumpReason::Cascade { via, dependency_to, .. }) = reason
                && !is_version_of(dependency_to, via)
            {
                return Err(format!(
                    "cascade target {dependency_to:?} of {} is not a version",
                    via.display_name()
                ));
            }
        }
        Ok(preview)
    }
}

/// Whether `text` is a version of `via`: in its ecosystem's grammar, or any implemented one for a bare id.
fn is_version_of(text: &str, via: &PackageId) -> bool {
    match via.ecosystem() {
        Some(ecosystem) => Version::parse_for_ecosystem(text, ecosystem).is_ok(),
        None => [VersionGrammar::SemVer, VersionGrammar::Pep440]
            .into_iter()
            .any(|grammar| Version::parse(text, grammar).is_ok()),
    }
}

pub fn build_release_preview(plan: &VersionPlan) -> ReleasePreview {
    let mut sorted: Vec<&PlannedBump> = plan.bumps.iter().collect();
    sorted.sort_by_key(|bump| std::cmp::Reverse(bump.severity));
    let packages = sorted
        .into_iter()
        .map(|bump| {
            let ecosystem = bump_ecosystem(bump);
            PackageRelease {
                name: bump.package.display_name().to_string(),
                release_id: ecosystem.and_then(|ecosystem| {
                    callisto_model::ReleasePackageId::new(ecosystem, bump.package.name())
                        .ok()
                        .map(|id| id.to_string())
                }),
                ecosystem: ecosystem.map_or("unknown", |ecosystem| ecosystem.prefix()).to_string(),
                from: bump.from.render().to_string(),
                to: bump.to.render().to_string(),
                severity: bump.severity,
                reason: bump.trigger.clone().map(BumpReason::with_rendered_versions),
            }
        })
        .collect();

    let (changes, bystanders) = collect_changes(plan);
    let findings = assess_with_changes(&plan.bumps, &changes);

    ReleasePreview {
        schema_version: RELEASE_PREVIEW_SCHEMA_VERSION,
        packages,
        changes,
        bystanders,
        findings,
        publish: None,
        unreleased: Vec::new(),
    }
}

impl ReleasePreview {
    /// Records, for each changeset change, the pull request that added it. A changeset not in `prs` keeps none.
    pub fn with_change_prs(mut self, prs: &std::collections::BTreeMap<String, u64>) -> Self {
        for change in &mut self.changes {
            if let ChangeKind::Changeset { filename, pr, .. } = &mut change.kind {
                // An archived note was added at the changesets root under its own name.
                let added_as = filename
                    .strip_prefix(crate::aggregate::ARCHIVED_ID_PREFIX)
                    .unwrap_or(filename);
                *pr = prs.get(added_as).copied();
            }
        }
        self
    }

    /// Adds the packages whose source changed since their last tag and that this release leaves out. They are a
    /// finding to read, not a blocker: many such changes are rightly internal.
    pub fn with_unreleased(mut self, unreleased: Vec<UnreleasedChange>) -> Self {
        if !unreleased.is_empty() {
            self.findings.push(Finding {
                id: FindingId::ChangedNotReleasing,
                level: FindingLevel::Pause,
                message: "Source changed since the last release, but this release does not include them. Add a changeset if the changes should ship.".to_owned(),
                packages: unreleased.iter().map(|change| change.package.clone()).collect(),
            });
        }
        self.unreleased = unreleased;
        self
    }

    /// The labels Callisto manages on the release PR, each marked with whether it applies. One list of the whole
    /// catalog, so a caller that only adds and removes by the `applied` flag never needs the names.
    pub fn pr_labels(&self) -> Vec<callisto_model::PrLabel> {
        let has = |id: FindingId| self.findings.iter().any(|finding| finding.id == id);
        let blocked = self.findings.iter().any(|finding| finding.level == FindingLevel::Stop);
        let breaking = has(FindingId::BreakingMarker) || has(FindingId::MajorBump);
        let action = has(FindingId::ActionRequired);
        let unreleased = has(FindingId::ChangedNotReleasing);
        let highest = self.packages.iter().map(|package| package.severity).max();
        let label = |name: &str, color: &str, description: &str, applied: bool| callisto_model::PrLabel {
            name: name.to_owned(),
            color: color.to_owned(),
            description: description.to_owned(),
            applied,
        };
        vec![
            label(
                "callisto: ready",
                "0e8a16",
                "Nothing in this release needs a second look",
                !(blocked || breaking || action || unreleased),
            ),
            label("callisto: blocked", "b60205", "Merging would fail the release", blocked),
            label(
                "callisto: breaking",
                "d93f0b",
                "A major bump or a Breaking: note",
                breaking,
            ),
            label(
                "callisto: action-required",
                "d93f0b",
                "A changeset asks users to act",
                action,
            ),
            label(
                "callisto: unreleased-changes",
                "fbca04",
                "A package changed but is not in this release",
                unreleased,
            ),
            label(
                "bump: major",
                "b60205",
                "Highest bump in this release",
                highest == Some(Severity::Major),
            ),
            label(
                "bump: minor",
                "fbca04",
                "Highest bump in this release",
                highest == Some(Severity::Minor),
            ),
            label(
                "bump: patch",
                "0e8a16",
                "Highest bump in this release",
                highest == Some(Severity::Patch),
            ),
        ]
    }

    /// Adds what planning the versioned tree's release said. A plan that refused is a finding that stops the release.
    pub fn with_publish(mut self, outlook: PublishOutlook) -> Self {
        if let PublishOutlook::Blocked { code, message } = &outlook {
            let message = match code {
                Some(code) => format!("{code}: {message}"),
                None => message.clone(),
            };
            self.findings.push(Finding {
                id: FindingId::ReleaseBlocked,
                level: FindingLevel::Stop,
                message,
                packages: Vec::new(),
            });
        }
        self.publish = Some(outlook);
        self
    }
}

/// The publish outlook of `preview` on the versioned tree: plans exactly the packages the preview bumps that publish
/// somewhere. A bumped package with no publish target, such as a private member of a fixed group, is released with its
/// group but cannot be selected on its own (E169), so it is left out of the selection rather than reported as a failure.
/// `None` when a bumped package cannot be named, so nothing is claimed.
pub fn publish_outlook_in<R: callisto_model::CommandRunner, D: crate::resolver::DependencyResolver>(
    ws: &crate::Workspace<'_, R, D>,
    preview: &ReleasePreview,
) -> Option<PublishOutlook> {
    let mut publishable: Vec<callisto_model::ReleasePackageId> = Vec::new();
    let mut versioned_only: Vec<String> = Vec::new();
    let owners = crate::commands::release_decision::ReleaseOwners::of(ws).ok()?;
    for package in &preview.packages {
        let id: callisto_model::ReleasePackageId = package.release_id.as_deref()?.parse().ok()?;
        if owners.get(&id).is_some_and(|package| package.is_release_point()) {
            publishable.push(id);
        } else {
            versioned_only.push(package.name.clone());
        }
    }
    let outlook = if publishable.is_empty() {
        publish_outlook(Ok(None))
    } else {
        publish_outlook(crate::commands::plan_workspace_release_offline(ws, &publishable))
    };
    Some(match outlook {
        PublishOutlook::Planned { releases, notes, .. } => PublishOutlook::Planned {
            releases,
            notes,
            versioned_only,
        },
        blocked => blocked,
    })
}

/// Reads the outcome of planning a release into what the PR body shows. Nothing is looked up on a registry or
/// published: a refusal here is one the release itself would hit.
pub fn publish_outlook(planned: Result<Option<LocalReleasePlan>, GraphError>) -> PublishOutlook {
    let plan = match planned {
        Ok(Some(plan)) => plan,
        Ok(None) => {
            return PublishOutlook::Planned {
                releases: Vec::new(),
                notes: Vec::new(),
                versioned_only: Vec::new(),
            }
        }
        Err(error) => {
            let code = miette::Diagnostic::code(&error).map(|code| code.to_string());
            return PublishOutlook::Blocked {
                code,
                message: error.to_string(),
            };
        }
    };

    let releases = group_operations(plan.intent.operations().iter().map(|operation| operation.id()));

    let mut notes: Vec<String> = Vec::new();
    if let Some(refusal) = &plan.tags_unbound {
        notes.push(format!(
            "{refusal}, so tags cannot be pushed until `origin` is a hosted remote."
        ));
    }
    notes.extend(plan.diagnostics.iter().map(|diagnostic| diagnostic.message.clone()));
    PublishOutlook::Planned {
        releases,
        notes,
        versioned_only: Vec::new(),
    }
}

/// A bare package name carries no ecosystem prefix, so fall back to the manifest it is written to.
fn bump_ecosystem(bump: &PlannedBump) -> Option<Ecosystem> {
    if let Some(ecosystem) = bump.package.ecosystem() {
        return Some(ecosystem);
    }
    bump.writes.iter().find_map(|VersionWriteTarget::Manifest(path)| {
        ManifestFormat::from_path(path).ok().map(|format| format.ecosystem())
    })
}

/// Identity used to merge one change across every package it bumps. A shared changeset's summary is copied into each
/// package it names, which is right for each package's own changelog and noise in a multi-package PR.
#[derive(Clone, PartialEq, Eq, Hash)]
enum ChangeKey {
    Changeset(String),
    Commit(String),
    PeerEscalation(PackageId, String),
    DependencyUpdate(PackageId, String),
    /// One per package whose changelog section could not render.
    Fallback(usize),
}

fn change_key(source: &ChangeSource) -> Option<ChangeKey> {
    match source {
        ChangeSource::Changeset { filename, .. } => Some(ChangeKey::Changeset(filename.clone())),
        ChangeSource::Commit { sha, .. } => Some(ChangeKey::Commit(sha.as_str().to_string())),
        ChangeSource::PeerEscalation { dependency, to } => {
            Some(ChangeKey::PeerEscalation(dependency.clone(), to.render().to_string()))
        }
        ChangeSource::DependencyUpdate { dependency, to, .. } => {
            Some(ChangeKey::DependencyUpdate(dependency.clone(), to.render().to_string()))
        }
        // Synthetic entries are emitted per package as `ChangeKey::Fallback` in `collect_changes`.
        // Group entries moved because their group did; the package table's reason column already says so.
        ChangeSource::Synthetic { .. } | ChangeSource::GroupUnion { .. } | ChangeSource::NewGroupMember { .. } => None,
    }
}

/// `None` for a source with nothing to say, matching `render_section`'s own empty-summary skip.
fn change_kind(source: &ChangeSource) -> Option<ChangeKind> {
    match source {
        ChangeSource::Changeset { filename, summary } => {
            if summary.trim().is_empty() {
                return None;
            }
            Some(ChangeKind::Changeset {
                filename: filename.clone(),
                summary: summary.clone(),
                pr: None,
            })
        }
        ChangeSource::Commit { subject, sha } => Some(ChangeKind::Commit {
            subject: subject.clone(),
            sha: sha.as_str().to_string(),
            short_sha: sha.short().to_string(),
        }),
        ChangeSource::DependencyUpdate { dependency, to, .. } => Some(ChangeKind::DependencyUpdate {
            dependency: dependency.display_name().to_string(),
            to: to.render().to_string(),
        }),
        ChangeSource::PeerEscalation { dependency, to } => Some(ChangeKind::PeerEscalation {
            dependency: dependency.display_name().to_string(),
            to: to.render().to_string(),
        }),
        ChangeSource::Synthetic { .. } | ChangeSource::GroupUnion { .. } | ChangeSource::NewGroupMember { .. } => None,
    }
}

fn collect_changes(plan: &VersionPlan) -> (Vec<Change>, Vec<String>) {
    let writes: HashMap<_, _> = plan.changelog_writes.iter().map(|w| (&w.input.package, w)).collect();
    let mut groups: IndexMap<ChangeKey, Change> = IndexMap::new();
    let mut bystanders = Vec::new();
    let mut fallbacks = 0usize;

    for bump in &plan.bumps {
        let write = writes
            .get(&bump.package)
            .copied()
            .filter(|w| crate::changelog::render_section(&w.input).is_ok());

        let Some(write) = write else {
            fallbacks += 1;
            groups.insert(
                ChangeKey::Fallback(fallbacks),
                Change {
                    kind: ChangeKind::Fallback {
                        reason: bump.trigger.clone().map(BumpReason::with_rendered_versions),
                    },
                    members: vec![ChangeMember {
                        package: bump.package.display_name().to_string(),
                        severity: bump.severity,
                    }],
                },
            );
            continue;
        };

        let mut substantive = false;
        for entry in &write.input.entries {
            if let ChangeSource::Synthetic { summary } = &entry.source {
                if !summary.trim().is_empty() {
                    substantive = true;
                    fallbacks += 1;
                    groups.insert(
                        ChangeKey::Fallback(fallbacks),
                        Change {
                            kind: ChangeKind::Fallback {
                                reason: bump.trigger.clone().map(BumpReason::with_rendered_versions),
                            },
                            members: vec![ChangeMember {
                                package: bump.package.display_name().to_string(),
                                severity: entry.severity,
                            }],
                        },
                    );
                }
                continue;
            }
            let (Some(key), Some(kind)) = (change_key(&entry.source), change_kind(&entry.source)) else {
                continue;
            };
            substantive = true;
            groups
                .entry(key)
                .or_insert_with(|| Change {
                    kind,
                    members: Vec::new(),
                })
                .members
                .push(ChangeMember {
                    package: bump.package.display_name().to_string(),
                    severity: entry.severity,
                });
        }
        if !substantive {
            bystanders.push(bump.package.display_name().to_string());
        }
    }

    let mut changes: Vec<Change> = groups.into_values().collect();
    changes.sort_by_key(|change| std::cmp::Reverse(change.max_severity()));
    (changes, bystanders)
}

impl Change {
    pub fn max_severity(&self) -> Severity {
        self.members
            .iter()
            .map(|member| member.severity)
            .max()
            .unwrap_or(Severity::None)
    }
}

/// The verdict from the bumps, plus a finding for each `Breaking:` and `Action:` marker in a change's summary. A
/// breaking marker means the release cannot be called backward compatible, whatever the bump says.
fn assess_with_changes(bumps: &[PlannedBump], changes: &[Change]) -> Vec<Finding> {
    let mut findings = assess(bumps);
    let markers = marker_findings(changes);
    if markers.iter().any(|finding| finding.id == FindingId::BreakingMarker) {
        findings.retain(|finding| finding.id != FindingId::Compatible);
    }
    findings.extend(markers);
    findings.extend(marker_bump_findings(bumps, changes));
    findings
}

/// A change marked `Breaking:` whose own bump is too low for it: major from 1.0.0, minor below. The marker is the
/// author's statement of intent and the bump is what ships, so a gap between them is worth a reviewer's second look.
fn marker_bump_findings(bumps: &[PlannedBump], changes: &[Change]) -> Vec<Finding> {
    let mut bumps_by_name: HashMap<String, &PlannedBump> = HashMap::with_capacity(bumps.len());
    for bump in bumps {
        bumps_by_name.entry(bump.package.display_name()).or_insert(bump);
    }
    let mut findings = Vec::new();
    for change in changes {
        let ChangeKind::Changeset { summary, .. } = &change.kind else {
            continue;
        };
        if !extract_markers(summary)
            .iter()
            .any(|marker| marker.kind == MarkerKind::Breaking)
        {
            continue;
        }
        for member in &change.members {
            let Some(&bump) = bumps_by_name.get(&member.package) else {
                continue;
            };
            let needed = if bump.from.is_pre_one() {
                Severity::Minor
            } else {
                Severity::Major
            };
            if member.severity < needed {
                findings.push(Finding {
                    id: FindingId::BreakingBumpMismatch,
                    level: FindingLevel::Pause,
                    message: format!(
                        "Marked Breaking, but this change bumps only `{}`; a breaking change needs `{needed}`.",
                        member.severity
                    ),
                    packages: vec![member.package.clone()],
                });
            }
        }
    }
    findings
}

fn marker_findings(changes: &[Change]) -> Vec<Finding> {
    let mut findings = Vec::new();
    for change in changes {
        let ChangeKind::Changeset { summary, .. } = &change.kind else {
            continue;
        };
        for marker in extract_markers(summary) {
            let id = match marker.kind {
                MarkerKind::Breaking => FindingId::BreakingMarker,
                MarkerKind::Action => FindingId::ActionRequired,
            };
            findings.push(Finding {
                id,
                level: FindingLevel::Pause,
                message: marker.text,
                packages: change.members.iter().map(|member| member.package.clone()).collect(),
            });
        }
    }
    findings
}

/// The preview of `plan` as `version` and `compose-pr-body` both show it: the plan's own facts plus the packages whose
/// source changed that the plan leaves out. One function, so the two commands cannot disagree.
pub fn build_release_preview_in<R: callisto_model::CommandRunner, D: crate::resolver::DependencyResolver>(
    ws: &crate::Workspace<'_, R, D>,
    plan: &VersionPlan,
) -> Result<ReleasePreview, GraphError> {
    let prs = crate::changeset_prs::changeset_pull_requests(ws.git_access(), &ws.config.changesets_dir)?;
    Ok(build_release_preview(plan)
        .with_change_prs(&prs)
        .with_unreleased(unreleased_changes(ws, plan)?))
}

/// Packages with source changes since their last tag that the plan does not bump, directly or through a group. A
/// package is only counted if it publishes somewhere, and tests, benches, examples, snapshots and Markdown do not count.
pub fn unreleased_changes<R: callisto_model::CommandRunner, D: crate::resolver::DependencyResolver>(
    ws: &crate::Workspace<'_, R, D>,
    plan: &VersionPlan,
) -> Result<Vec<UnreleasedChange>, GraphError> {
    let tags = ws.tags()?;
    // A package never released has no baseline, so nothing "changed since the last release".
    let publishable: Vec<&callisto_model::Package> = ws
        .graph
        .packages()
        .filter(|package| package.is_release_point())
        .filter(|package| tags.last_tag(&package.id).is_some())
        .collect();
    let bumped: std::collections::BTreeSet<PackageId> = plan.bumps.iter().map(|bump| bump.package.clone()).collect();
    let changed = changed_source_files_of_uncovered(
        &publishable,
        tags,
        ws.git_access(),
        &bumped,
        &ws.config.groups,
        DEFAULT_IGNORED_PATHS,
    )?;
    Ok(uncovered_changes(&changed, &bumped, &ws.config.groups)
        .into_iter()
        .map(|id| UnreleasedChange {
            files: changed.get(&id).map_or(0, Vec::len),
            package: id.display_name(),
        })
        .collect())
}

/// What a reviewer should know before merging. Below 1.0.0 a minor bump is where breaking changes go, so it is
/// never called compatible.
pub fn assess(bumps: &[PlannedBump]) -> Vec<Finding> {
    if bumps.iter().any(|bump| bump.severity == Severity::Major) {
        return vec![Finding {
            id: FindingId::MajorBump,
            level: FindingLevel::Pause,
            message: "This release contains major breaking changes. Review the changes below before merging."
                .to_owned(),
            packages: Vec::new(),
        }];
    }
    let pre_one_minor = bumps
        .iter()
        .any(|bump| bump.severity == Severity::Minor && bump.from.is_pre_one());
    if pre_one_minor {
        return vec![Finding {
            id: FindingId::PreOneMinor,
            level: FindingLevel::Pause,
            message: "Minor bumps below 1.0.0 can include breaking changes, so read the changes below before merging."
                .to_owned(),
            packages: Vec::new(),
        }];
    }
    vec![Finding {
        id: FindingId::Compatible,
        level: FindingLevel::Info,
        message: "All changes are backward compatible.".to_owned(),
        packages: Vec::new(),
    }]
}

/// One row per released distribution. Rows are keyed by the qualified identity, so `cargo/shared` and `npm/shared`
/// stay apart; a row is labelled with the bare name unless two rows share it.
fn group_operations<'a>(
    operations: impl IntoIterator<Item = &'a callisto_model::ReleaseOperationId>,
) -> Vec<PublishTargets> {
    use callisto_model::ReleaseOperationRole;

    let mut releases: IndexMap<String, PublishTargets> = IndexMap::new();
    for id in operations {
        let qualified = id.package.to_string();
        let release = releases.entry(qualified.clone()).or_insert_with(|| PublishTargets {
            package: qualified,
            version: id.version.render().to_owned(),
            registries: Vec::new(),
            tag: false,
            github_release: false,
            artifacts: 0,
        });
        match &id.role {
            ReleaseOperationRole::RegistryPublish { registry } => {
                release
                    .registries
                    .push(registry.registry_key().display_name().to_owned());
            }
            ReleaseOperationRole::PlatformPublish { registry, .. } => {
                let name = format!("{} (platform packages)", registry.registry_key().display_name());
                if !release.registries.contains(&name) {
                    release.registries.push(name);
                }
            }
            ReleaseOperationRole::Tag => release.tag = true,
            ReleaseOperationRole::ForgeRelease => release.github_release = true,
            ReleaseOperationRole::ArtifactUpload { .. } => release.artifacts += 1,
            ReleaseOperationRole::ForgePublish => {}
        }
    }

    let mut rows: Vec<PublishTargets> = releases.into_values().collect();
    fn bare(qualified: &str) -> &str {
        qualified.split_once('/').map_or(qualified, |(_, name)| name)
    }
    let mut bare_counts: HashMap<&str, usize> = HashMap::with_capacity(rows.len());
    for row in &rows {
        *bare_counts.entry(bare(&row.package)).or_insert(0) += 1;
    }
    let shared_names: std::collections::HashSet<String> = bare_counts
        .into_iter()
        .filter(|(_, count)| *count > 1)
        .map(|(name, _)| name.to_owned())
        .collect();
    for row in &mut rows {
        let name = bare(&row.package);
        if !shared_names.contains(name) {
            row.package = name.to_owned();
        }
    }
    rows
}

#[cfg(test)]
mod tests;
