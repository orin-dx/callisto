use callisto_model::{BumpReason, CommandRunner, ComposePrBodyReport, Severity, SCHEMA_VERSION};

use crate::changelog::render::{
    commit_bullet, dependency_bullet, indent_changeset_summary, peer_bullet, DEPENDENCY_HEADING,
};
use crate::commands::version::plan_version;
use crate::error::GraphError;
use crate::infer::SeverityInference;
use crate::release_preview::{
    Change, ChangeKind, Finding, FindingLevel, PublishOutlook, PublishTargets, ReleasePreview, FINDING_ACTION_REQUIRED,
    FINDING_BREAKING_BUMP_MISMATCH, FINDING_BREAKING_MARKER, FINDING_MAJOR_BUMP, FINDING_UNRELEASED_CHANGES,
};
use crate::resolver::DependencyResolver;
use crate::Workspace;

#[derive(Clone, Debug, Default)]
pub struct PrBodyOptions {
    pub existing_body: Option<String>,
    pub branch: Option<String>,
}

fn severity_emoji(severity: Severity) -> &'static str {
    match severity {
        Severity::Major => "🔴",
        Severity::Minor => "🟡",
        Severity::Patch => "🟢",
        Severity::None => "⚪",
    }
}

/// A changeset's label when its summary is empty, from its filename.
fn changeset_label(filename: &str) -> String {
    format!("`{}`", filename.strip_suffix(".md").unwrap_or(filename))
}

/// Text for a package with no renderable changelog entries, from why it bumps.
fn fallback_reason_text(reason: &Option<BumpReason<String>>) -> String {
    match reason {
        Some(reason) => match reason {
            BumpReason::Changeset { changesets } => {
                format!("Associated changesets: `{}`", changesets.join("`, `"))
            }
            BumpReason::Cascade {
                via,
                spec,
                dependency_to,
                ..
            } => {
                format!(
                    "Automatic dependency cascade triggered by `{}` (spec `{}` target `{}`).",
                    via.display_name(),
                    spec,
                    dependency_to
                )
            }
            BumpReason::PeerEscalation { via, spec } => {
                format!(
                    "Peer dependency escalation triggered by `{}` (spec `{}`).",
                    via.display_name(),
                    spec
                )
            }
            BumpReason::FixedGroupUnion { group } => {
                format!("Fixed group synchronization for group `{}`.", group.as_str())
            }
            BumpReason::LinkedGroupUnion { group } => {
                format!("Linked group version alignment for group `{}`.", group.as_str())
            }
            BumpReason::Inference { commits, .. } => {
                format!("Inferred from {commits} commit(s) since the last release.")
            }
            BumpReason::PreRelease { tag } => {
                format!("Pre-release finalization (tag `{tag}`).")
            }
            BumpReason::NewGroupMember { group } => {
                format!("New member of group `{}`.", group.as_str())
            }
            _ => "_No changelog entries available._".to_string(),
        },
        None => "_No changelog entries available._".to_string(),
    }
}

/// More changesets than this are counted in the Triggered by column rather than named.
const MAX_NAMED_CHANGESETS: usize = 3;

/// The changesets as code spans, or `None` when there are too many to name.
fn changeset_names(changesets: &[String]) -> Option<String> {
    (changesets.len() <= MAX_NAMED_CHANGESETS).then(|| {
        let names: Vec<String> = changesets.iter().map(|name| name.replace('|', "\\|")).collect();
        format!("`{}`", names.join("`, `"))
    })
}

fn reason_cell(reason: &Option<BumpReason<String>>) -> String {
    match reason {
        Some(BumpReason::Changeset { changesets }) => match changeset_names(changesets) {
            Some(names) => format!("Changeset ({names})"),
            None => format!("{} changesets", changesets.len()),
        },
        Some(BumpReason::Cascade { via, .. }) => {
            format!("Cascade from `{}`", via.display_name())
        }
        Some(BumpReason::PeerEscalation { via, .. }) => {
            format!("Peer escalation from `{}`", via.display_name())
        }
        Some(BumpReason::FixedGroupUnion { group }) => {
            format!("Fixed group `{}`", group.as_str())
        }
        Some(BumpReason::LinkedGroupUnion { group }) => {
            format!("Linked group `{}`", group.as_str())
        }
        Some(BumpReason::Inference { commits, .. }) => {
            format!("Inferred ({commits} commits)")
        }
        Some(BumpReason::PreRelease { tag }) => {
            format!("Prerelease (`{tag}`)")
        }
        Some(BumpReason::NewGroupMember { group }) => {
            format!("New member (`{}`)", group.as_str())
        }
        _ => "Package bump".to_string(),
    }
}

pub fn compose_pr_body<R: CommandRunner, D: DependencyResolver, I: SeverityInference>(
    ws: &Workspace<'_, R, D>,
    inference: &I,
    opts: &PrBodyOptions,
) -> Result<ComposePrBodyReport, GraphError> {
    let plan = plan_version(ws, inference, &crate::commands::version::VersionOptions::default())?;
    let preview = crate::release_preview::build_release_preview_in(ws, &plan)?;
    Ok(render_pr_body_from_preview(&preview, opts))
}

/// The PR body for a preview, e.g. one written earlier by `version --emit-preview`.
pub fn render_pr_body_from_preview(preview: &ReleasePreview, opts: &PrBodyOptions) -> ComposePrBodyReport {
    ComposePrBodyReport {
        schema_version: SCHEMA_VERSION,
        body: render_pr_body(preview, opts),
        labels: preview.pr_labels(),
        diagnostics: Vec::new(),
    }
}

fn workflow_instructions(branch: &str) -> String {
    let mut out = String::new();
    out.push_str("<details>\n<summary><b>Release Workflow Instructions</b></summary>\n\n");
    out.push_str("- **Merging this PR**: Merging publishes all updated packages to their release registries.\n");
    out.push_str("- **Adding more changesets**: If additional changesets land on the base branch, Callisto will automatically re-calculate and update this PR.\n");
    out.push_str(&format!(
        "- **Manual edits**: Each push to the base branch rebuilds `{branch}`, overwriting edits made there. Change the changesets on the base branch instead.\n\n"
    ));
    out.push_str("</details>\n");
    out
}

fn render_pr_body(notes: &ReleasePreview, opts: &PrBodyOptions) -> String {
    let mut body = String::new();

    // Preserve custom user notes above ## Release Preview if an existing body was passed
    if let Some(ref existing) = opts.existing_body
        && let Some((prefix, _)) = existing.split_once("## Release Preview")
        && !prefix.trim().is_empty()
    {
        body.push_str(prefix);
        if !prefix.ends_with('\n') {
            body.push('\n');
        }
    }

    body.push_str("## Release Preview\n\n");
    body.push_str("This automated PR was generated by [Callisto](https://github.com/orin-dx/callisto). Merging this PR will publish the updated packages to their release targets.\n\n");

    let branch = opts.branch.as_deref().unwrap_or("callisto/version-packages");

    if notes.packages.is_empty() {
        body.push_str("> [!NOTE]\n");
        body.push_str("> **No pending changesets found.** No package is queued for versioning.\n\n");
        body.push_str(&attention(&notes.findings));
        body.push_str(&workflow_instructions(branch));
        return body;
    }

    // Major-first (the order `notes.packages` already has): a reviewer's real question is "is anything breaking,"
    // and that must be answerable from the top of the table without scanning every row.
    body.push_str("### 📊 Release Summary\n\n");
    body.push_str("| Package | Ecosystem | Current | Target | Bump | Triggered by |\n");
    body.push_str("| :--- | :--- | :--- | :--- | :--- | :--- |\n");
    for package in &notes.packages {
        body.push_str(&format!(
            "| `{}` | `{}` | `{}` | **`{}`** | {} `{}` | {} |\n",
            package.name,
            package.ecosystem,
            package.from,
            package.to,
            severity_emoji(package.severity),
            package.severity,
            reason_cell(&package.reason)
        ));
    }
    body.push('\n');

    body.push_str(&callout(&notes.findings, notes.packages.len()));
    body.push_str(&attention(&notes.findings));
    if let Some(PublishOutlook::Planned {
        releases,
        notes,
        versioned_only,
    }) = &notes.publish
    {
        body.push_str(&publish_section(releases, notes, versioned_only));
    }

    // Grouped by underlying change, not by package, so a changeset naming several packages renders once.
    body.push_str("### 📦 What's Changing\n\n");

    if !notes.bystanders.is_empty() {
        let names: Vec<String> = notes.bystanders.iter().map(|name| format!("`{name}`")).collect();
        body.push_str(&format!(
            "_Also bumped with no direct change of their own (released together via a fixed/linked group): {}._\n\n",
            names.join(", ")
        ));
    }

    body.push_str(&format!(
        "**{} change(s) across {} package(s):**\n\n",
        notes.changes.len(),
        notes.packages.len()
    ));

    for level in [Severity::Major, Severity::Minor, Severity::Patch] {
        let in_level: Vec<&Change> = notes
            .changes
            .iter()
            .filter(|change| change_level(change) == level)
            .collect();
        if in_level.is_empty() {
            continue;
        }
        body.push_str(&format!("#### {} {}\n\n", severity_emoji(level), level_title(level)));
        render_level(&mut body, level, &in_level);
    }

    body.push_str(&workflow_instructions(branch));
    body
}

/// Changes are grouped by their highest bump; a bump of `none` reads as a patch, and a dependency update is always a
/// patch, as in the changelog.
fn change_level(change: &Change) -> Severity {
    if matches!(change.kind, ChangeKind::DependencyUpdate { .. }) {
        return Severity::Patch;
    }
    match change.max_severity() {
        Severity::None => Severity::Patch,
        level => level,
    }
}

fn level_title(level: Severity) -> &'static str {
    match level {
        Severity::Major => "Major",
        Severity::Minor => "Minor",
        Severity::Patch | Severity::None => "Patch",
    }
}

/// One group's collapsible block: a summary written here, then each change as the changelog will render it.
fn render_level(body: &mut String, level: Severity, changes: &[&Change]) {
    let open = if level == Severity::Major { " open" } else { "" };
    let noun = if changes.len() == 1 { "change" } else { "changes" };
    body.push_str(&format!(
        "<details{open}>\n<summary>{}: {} {noun}</summary>\n\n",
        level_title(level),
        changes.len()
    ));
    for bullet in changes.iter().filter_map(|change| change_bullet(change)) {
        body.push_str(&bullet);
    }
    body.push_str(&dependency_updates(changes));
    body.push_str("</details>\n\n");
}

/// The changelog's one nested "Dependency updates" block for the group, each update naming its own packages.
fn dependency_updates(changes: &[&Change]) -> String {
    let mut out = String::new();
    for change in changes {
        if let ChangeKind::DependencyUpdate { dependency, to } = &change.kind {
            if out.is_empty() {
                out.push_str(DEPENDENCY_HEADING);
            }
            let names: Vec<String> = change.members.iter().map(|m| format!("`{}`", m.package)).collect();
            out.push_str(&format!(
                "{} · affects {}\n",
                dependency_bullet(dependency, to),
                names.join(", ")
            ));
        }
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// The changelog's bullet for the change, then who it affects and the pull request that added it.
/// Dependency updates have no bullet: they render as one block per group.
fn change_bullet(change: &Change) -> Option<String> {
    let mut bullet = match &change.kind {
        ChangeKind::Changeset { summary, filename, .. } => match indent_changeset_summary(summary) {
            Some(indented) => format!("- {indented}\n"),
            None => format!("- {}\n", changeset_label(filename)),
        },
        ChangeKind::Fallback { reason } => {
            format!("- `{}`: {}\n", change.members[0].package, fallback_reason_text(reason))
        }
        ChangeKind::Commit { subject, short_sha, .. } => commit_bullet(subject, short_sha),
        ChangeKind::PeerEscalation { dependency, to } => peer_bullet(dependency, to),
        ChangeKind::DependencyUpdate { .. } => return None,
    };
    if !matches!(change.kind, ChangeKind::Fallback { .. }) {
        let affected: Vec<String> = change
            .members
            .iter()
            .map(|member| format!("`{}`", member.package))
            .collect();
        let pr = match &change.kind {
            ChangeKind::Changeset { pr: Some(pr), .. } => format!(" · #{pr}"),
            _ => String::new(),
        };
        bullet.push_str(&format!("\n  Affects {}{pr}\n", affected.join(", ")));
    }
    bullet.push('\n');
    Some(bullet)
}

/// Where merging will publish each package, from planning the versioned tree's release.
fn publish_section(releases: &[PublishTargets], notes: &[String], versioned_only: &[String]) -> String {
    let mut out = String::new();
    if !releases.is_empty() {
        out.push_str("### 🚀 Merging will publish\n\n| Package | Goes to |\n| :--- | :--- |\n");
    }
    for release in releases {
        let mut targets = release.registries.clone();
        if release.tag {
            targets.push("git tag".to_owned());
        }
        if release.github_release {
            targets.push("GitHub release".to_owned());
        }
        if release.artifacts > 0 {
            let noun = if release.artifacts == 1 { "asset" } else { "assets" };
            targets.push(format!("{} {noun}", release.artifacts));
        }
        out.push_str(&format!(
            "| `{}` `{}` | {} |\n",
            release.package,
            release.version,
            targets.join(" · ")
        ));
    }
    if !releases.is_empty() {
        out.push('\n');
    }
    if !versioned_only.is_empty() {
        let names: Vec<String> = versioned_only.iter().map(|name| format!("`{name}`")).collect();
        out.push_str(&format!(
            "Versioned, not published: {} (no publish target).\n\n",
            names.join(", ")
        ));
    }
    if !releases.is_empty() {
        for note in notes {
            out.push_str(&format!("_{note}_\n\n"));
        }
    }
    out
}

/// The callout that opens the release PR body.
fn callout(findings: &[Finding], package_count: usize) -> String {
    if let Some(stop) = findings.iter().find(|finding| finding.level == FindingLevel::Stop) {
        return format!(
            "> [!CAUTION]\n> **This release would fail**: {}\n> The release workflow runs the same step and would stop with this error after merge. Fix it before merging.\n\n",
            stop.message
        );
    }
    if let Some(major) = findings.iter().find(|finding| finding.id == FINDING_MAJOR_BUMP) {
        return format!(
            "> [!WARNING]\n> **Major Version Bumps Detected**: {}\n\n",
            major.message
        );
    }
    let verdict = findings
        .iter()
        .find(|finding| matches!(finding.id.as_str(), "pre-1.0-minor" | "compatible"))
        .map_or("Read the items below before merging.", |finding| {
            finding.message.as_str()
        });
    format!("> [!NOTE]\n> **{package_count} package(s)** queued for versioning. {verdict}\n\n")
}

/// What a reader of the release should see before merging: breaking and action markers from the changesets, and
/// packages whose changes this release leaves out.
fn attention(findings: &[Finding]) -> String {
    let items: String = findings
        .iter()
        .filter_map(|finding| {
            let label = match finding.id.as_str() {
                FINDING_BREAKING_MARKER => "Breaking",
                FINDING_ACTION_REQUIRED => "Action required",
                FINDING_BREAKING_BUMP_MISMATCH => "Check the bump",
                FINDING_UNRELEASED_CHANGES => "Changed, not releasing",
                _ => return None,
            };
            let who: Vec<String> = finding.packages.iter().map(|package| format!("`{package}`")).collect();
            Some(format!("> - **{label}** ({}): {}\n", who.join(", "), finding.message))
        })
        .collect();
    if items.is_empty() {
        return String::new();
    }
    format!("> [!IMPORTANT]\n> **Read before merging**\n{items}\n")
}

#[cfg(test)]
fn review_callout(bumps: &[crate::plan::PlannedBump]) -> String {
    callout(&crate::release_preview::assess(bumps), bumps.len())
}

#[cfg(test)]
mod tests;
