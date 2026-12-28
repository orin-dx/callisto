use callisto_model::{GroupKind, Severity};

use crate::changelog::{ChangeSource, ChangelogError, ChangelogInput, ChangelogLayout, ChangelogStyle};

pub(crate) fn indent_changeset_summary(summary: &str) -> Option<String> {
    let normalized = summary.replace("\r\n", "\n").replace('\r', "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let first = lines.iter().position(|line| !line.trim().is_empty())?;
    let last = lines
        .iter()
        .rposition(|line| !line.trim().is_empty())
        .expect("a non-empty slice with a first non-blank line has a last one");

    let mut indented = String::new();
    for (index, line) in lines[first..=last].iter().enumerate() {
        if index > 0 {
            indented.push('\n');
        }
        if line.trim().is_empty() {
            continue;
        }
        if index > 0 {
            indented.push_str("  ");
        }
        indented.push_str(line);
    }
    Some(indented)
}

/// The bump-group headings of a grouped section, highest first.
pub(crate) const BUMP_GROUP_HEADINGS: [&str; 3] = ["### Major Changes", "### Minor Changes", "### Patch Changes"];
/// The opening of the bullet saying a package was released with its group.
pub(crate) const GROUP_UNION_PREFIX: &str = "- Released together with the `";
/// The opening of the bullet saying a package joined a group.
pub(crate) const GROUP_JOIN_PREFIX: &str = "- Joined the `";

/// PR attribution suffix for a changeset bullet headline, or empty when no PR is known.
fn pr_suffix(filename: &str, style: &ChangelogStyle) -> String {
    let id = filename
        .strip_prefix(crate::aggregate::ARCHIVED_ID_PREFIX)
        .unwrap_or(filename);
    let Some(&pr) = style.changeset_prs.get(id) else {
        return String::new();
    };
    match style.repository.as_deref() {
        Some(slug) => format!(" ([#{pr}](https://github.com/{slug}/pull/{pr}))"),
        None => format!(" (#{pr})"),
    }
}

/// The bullet for one entry; `None` for a dependency update (rendered as one block) and for an empty summary.
fn entry_bullet(source: &ChangeSource, style: Option<&ChangelogStyle>) -> Option<String> {
    match source {
        ChangeSource::Changeset { filename, summary } => indent_changeset_summary(summary).map(|indented| {
            let suffix = style.map(|s| pr_suffix(filename, s)).unwrap_or_default();
            if suffix.is_empty() {
                format!("- {indented}\n")
            } else if let Some((first, rest)) = indented.split_once('\n') {
                format!("- {first}{suffix}\n{rest}\n")
            } else {
                format!("- {indented}{suffix}\n")
            }
        }),
        ChangeSource::Synthetic { summary } => {
            indent_changeset_summary(summary).map(|indented| format!("- {indented}\n"))
        }
        ChangeSource::Commit { subject, sha } => Some(commit_bullet(subject, sha.short())),
        ChangeSource::DependencyUpdate { .. } => None,
        ChangeSource::PeerEscalation { dependency, to } => Some(peer_bullet(&dependency.display_name(), to.render())),
        ChangeSource::GroupUnion { group, kind } => {
            let k_str = match kind {
                GroupKind::Fixed => "fixed",
                GroupKind::Linked => "linked",
            };
            Some(format!("{GROUP_UNION_PREFIX}{group}` {k_str} group.\n"))
        }
        ChangeSource::NewGroupMember { group } => Some(format!("{GROUP_JOIN_PREFIX}{group}` group at this version.\n")),
    }
}

pub(crate) fn commit_bullet(subject: &str, short_sha: &str) -> String {
    format!("- {subject} ({short_sha})\n")
}

pub(crate) fn peer_bullet(dependency: &str, to: &str) -> String {
    format!("- Peer dependency `{dependency}` requires `{to}`\n")
}

pub(crate) const DEPENDENCY_HEADING: &str = "- Dependency updates\n";

/// The nested "Dependency updates" bullet; empty when there are none.
pub(crate) fn dependency_block(dep_updates: &[(&str, &str)]) -> String {
    if dep_updates.is_empty() {
        return String::new();
    }
    let mut out = String::from(DEPENDENCY_HEADING);
    for (dep, to_ver) in dep_updates {
        out.push_str(&dependency_bullet(dep, to_ver));
        out.push('\n');
    }
    out
}

/// One nested update bullet, without its trailing newline.
pub(crate) fn dependency_bullet(dep: &str, to_ver: &str) -> String {
    format!("  - `{dep}` → `{to_ver}`")
}

fn meta_line(date: Option<&str>, compare_url: Option<&str>) -> Option<String> {
    let link = compare_url.map(|url| format!("[compare]({url})"));
    match (date, link) {
        (Some(date), Some(link)) => Some(format!("_{date} · {link}_")),
        (Some(date), None) => Some(format!("_{date}_")),
        (None, Some(link)) => Some(format!("_{link}_")),
        (None, None) => None,
    }
}

pub fn render_section(input: &ChangelogInput) -> Result<String, ChangelogError> {
    if input.entries.is_empty() {
        return Err(ChangelogError::EmptyInput);
    }
    for entry in &input.entries {
        if entry.severity == Severity::None {
            return Err(ChangelogError::SeverityNoneEntry);
        }
    }

    let mut out = String::new();

    let heading = match &input.to {
        Some(v) => format!("## {}", v.render()),
        None => "## Unreleased".to_string(),
    };
    out.push_str(&heading);
    out.push('\n');
    out.push('\n');

    let rendered: Vec<(String, String)> = input
        .entries
        .iter()
        .filter_map(|entry| match &entry.source {
            ChangeSource::DependencyUpdate { dependency, to, .. } => {
                Some((dependency.display_name().to_string(), to.render().to_string()))
            }
            _ => None,
        })
        .collect();
    let dep_updates: Vec<(&str, &str)> = rendered.iter().map(|(dep, to)| (dep.as_str(), to.as_str())).collect();

    match input.style.layout {
        ChangelogLayout::Flat => {
            for entry in &input.entries {
                if let Some(bullet) = entry_bullet(&entry.source, None) {
                    out.push_str(&bullet);
                }
            }
            out.push_str(&dependency_block(&dep_updates));
        }
        ChangelogLayout::Grouped => {
            if let Some(line) = meta_line(input.style.date.as_deref(), input.style.compare_url.as_deref()) {
                out.push_str(&line);
                out.push_str("\n\n");
            }
            // A member with nothing of its own gets no bump heading: it did not make a minor or patch change.
            if input.entries.iter().all(|entry| {
                matches!(
                    entry.source,
                    ChangeSource::GroupUnion { .. } | ChangeSource::NewGroupMember { .. }
                )
            }) {
                out.extend(
                    input
                        .entries
                        .iter()
                        .filter_map(|entry| entry_bullet(&entry.source, None)),
                );
                return Ok(out);
            }
            let mut groups = Vec::new();
            for (severity, heading) in [Severity::Major, Severity::Minor, Severity::Patch]
                .into_iter()
                .zip(BUMP_GROUP_HEADINGS)
            {
                let mut body: String = input
                    .entries
                    .iter()
                    .filter(|entry| entry.severity == severity)
                    .filter_map(|entry| entry_bullet(&entry.source, Some(&input.style)))
                    .collect();
                // Dependency updates always sit under Patch, whatever severity their entry carries.
                if severity == Severity::Patch {
                    body.push_str(&dependency_block(&dep_updates));
                }
                if !body.is_empty() {
                    groups.push(format!("{heading}\n\n{body}"));
                }
            }
            out.push_str(&groups.join("\n"));
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests;
