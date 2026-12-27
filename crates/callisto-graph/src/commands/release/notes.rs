//! The one changelog-section reader behind release notes.

use std::collections::HashSet;
use std::path::Path;

use callisto_model::Version;

use crate::error::GraphError;

use crate::changelog::render::BUMP_GROUP_HEADINGS;

use super::provider::{NotesFallback, ReleaseNotes};

/// The non-empty `## {version}` section of the changelog at `root.join(changelog)`, or why there is none. A changelog
/// that is there but cannot be read is an error, not a reason: the notes would silently differ from what was reviewed.
fn changelog_section(
    root: &Path,
    changelog: &Path,
    version: &Version,
) -> Result<Result<String, NotesFallback>, GraphError> {
    let path = root.join(changelog);
    let content = match callisto_model::strict_fs::read_optional(&path) {
        Ok(Some(content)) => content,
        Ok(None) => return Ok(Err(NotesFallback::FileMissing)),
        Err(error) => {
            return Err(GraphError::ReleaseInputRead {
                path,
                message: error.to_string(),
            })
        }
    };
    Ok(match crate::changelog::find_section(&content, version) {
        None => Err(NotesFallback::SectionMissing),
        Some("") => Err(NotesFallback::SectionEmpty),
        Some(section) => Ok(section.to_owned()),
    })
}

/// Release notes for a package: its changelog section, else generated notes and why.
///
/// # Errors
///
/// The changelog exists but cannot be read.
pub(crate) fn release_notes(
    root: &Path,
    changelog: Option<&Path>,
    version: &Version,
) -> Result<ReleaseNotes, GraphError> {
    let Some(changelog) = changelog else {
        return Ok(ReleaseNotes::Generated {
            reason: NotesFallback::NotConfigured,
        });
    };
    Ok(match changelog_section(root, changelog, version)? {
        Ok(section) => ReleaseNotes::Section(section),
        Err(reason) => ReleaseNotes::Generated { reason },
    })
}

/// A fixed-group member's changelog line that only says it was released with the group.
fn is_group_boilerplate(entry: &str) -> bool {
    use crate::changelog::render::{GROUP_JOIN_PREFIX, GROUP_UNION_PREFIX};
    entry.starts_with(GROUP_UNION_PREFIX) || entry.starts_with(GROUP_JOIN_PREFIX)
}

fn group_of(line: &str) -> Option<usize> {
    BUMP_GROUP_HEADINGS.iter().position(|heading| *heading == line)
}

/// For each line of `text`, the bump group it opens. A group heading inside fenced code is an example, not a boundary,
/// so the shared fence tracker decides which lines count.
fn group_openers(text: &str) -> Vec<Option<usize>> {
    let mut fences = crate::changelog::markdown::Fences::default();
    text.lines()
        .map(|line| if fences.is_code(line) { None } else { group_of(line) })
        .collect()
}

/// The changelog entries of a section: each `- ` bullet with its indented continuation lines, and the index of the
/// bump group it sits under (`None` in a flat section).
fn entries(section: &str) -> Vec<(Option<usize>, String)> {
    let mut entries: Vec<(Option<usize>, String)> = Vec::new();
    let mut group = None;
    let mut fences = crate::changelog::markdown::Fences::default();
    for line in section.lines() {
        let in_code = fences.is_code(line);
        if let Some(index) = group_of(line).filter(|_| !in_code) {
            group = Some(index);
            continue;
        }
        match entries.last_mut() {
            Some((_, last)) if line.starts_with(' ') || line.is_empty() => {
                last.push('\n');
                last.push_str(line);
            }
            _ if !in_code && line.starts_with("- ") => entries.push((group, line.to_owned())),
            _ => {}
        }
    }
    entries
        .into_iter()
        .map(|(group, entry)| (group, entry.trim_end().to_owned()))
        .collect()
}

/// `kept` (a grouped section) with each extra entry added to the bump group it came from. A group the section lacks is
/// created in order, an entry from a flat mate goes under Patch, and a group left with no entry is dropped.
fn merge_into_groups(kept: &str, extra: &[(Option<usize>, String)]) -> String {
    let mut preamble: Vec<&str> = Vec::new();
    let mut groups: [Vec<String>; 3] = Default::default();
    let mut current: Option<usize> = None;
    for (line, opens) in kept.lines().zip(group_openers(kept)) {
        match opens {
            Some(index) => current = Some(index),
            None => match current {
                Some(index) => groups[index].push(line.to_owned()),
                None => preamble.push(line),
            },
        }
    }
    for (group, entry) in extra {
        let body = &mut groups[group.unwrap_or(2)];
        while body.last().is_some_and(String::is_empty) {
            body.pop();
        }
        if body
            .last()
            .is_some_and(|last| !last.starts_with("- ") && !last.starts_with(' '))
        {
            body.push(String::new());
        }
        body.extend(entry.lines().map(str::to_owned));
    }
    let mut blocks: Vec<String> = Vec::new();
    let preamble = preamble.join("\n").trim().to_owned();
    if !preamble.is_empty() {
        blocks.push(preamble);
    }
    for (heading, body) in BUMP_GROUP_HEADINGS.iter().zip(&groups) {
        let body = body.join("\n").trim().to_owned();
        if !body.is_empty() {
            blocks.push(format!("{heading}\n\n{body}"));
        }
    }
    blocks.join("\n\n")
}

/// The section with its group boilerplate bullets removed; every other line is kept as written.
fn without_boilerplate(section: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut skipping = false;
    let mut fences = crate::changelog::markdown::Fences::default();
    for line in section.lines() {
        let in_code = fences.is_code(line);
        if !in_code && is_group_boilerplate(line) {
            skipping = true;
        } else if !in_code && skipping && line.starts_with(' ') {
            continue;
        } else {
            skipping = false;
            if !(line.is_empty() && !in_code && kept.last().is_none_or(|last| last.is_empty())) {
                kept.push(line);
            }
        }
    }
    kept.join("\n").trim().to_owned()
}

/// Release notes for a package in a fixed group: its own changelog section, then the entries that the group's other
/// members recorded for the same version, each marked with the member it came from. The group is released as one
/// unit, so a change recorded against a member that owns no release still belongs in the release's notes. An entry
/// that is only the group boilerplate, or that the notes already hold, is left out. With no entry from another member
/// the notes are exactly [`release_notes`], and a package with no section of its own gets generated notes.
///
/// # Errors
///
/// A changelog exists but cannot be read.
pub(crate) fn group_release_notes(
    root: &Path,
    changelog: Option<&Path>,
    members: &[(String, &Path)],
    version: &Version,
) -> Result<ReleaseNotes, GraphError> {
    let own = release_notes(root, changelog, version)?;
    let ReleaseNotes::Section(text) = &own else {
        return Ok(own);
    };
    let mut seen: HashSet<String> = entries(text)
        .iter()
        .filter_map(|(_, entry)| entry.strip_prefix("- "))
        .map(str::to_owned)
        .collect();
    let mut extra: Vec<(Option<usize>, String)> = Vec::new();
    for (name, member_changelog) in members {
        let Ok(section) = changelog_section(root, member_changelog, version)? else {
            continue;
        };
        for (group, entry) in entries(&section) {
            let Some(body) = entry.strip_prefix("- ") else {
                continue;
            };
            if is_group_boilerplate(&entry) || !seen.insert(body.to_owned()) {
                continue;
            }
            extra.push((group, format!("- `{name}`: {body}")));
        }
    }
    if extra.is_empty() {
        return Ok(own);
    }
    let kept = without_boilerplate(text);
    // An owner with nothing of its own has no group headings, yet its mates' groups still apply.
    let grouped_owner = group_openers(&kept).iter().any(Option::is_some);
    let owner_has_no_entries = entries(&kept).is_empty();
    if grouped_owner || (owner_has_no_entries && extra.iter().any(|(group, _)| group.is_some())) {
        return Ok(ReleaseNotes::Section(merge_into_groups(&kept, &extra)));
    }
    let extra = extra.into_iter().map(|(_, entry)| entry).collect::<Vec<_>>().join("\n");
    let ends_in_list = kept
        .lines()
        .last()
        .is_none_or(|last| last.starts_with("- ") || last.starts_with(' '));
    Ok(ReleaseNotes::Section(match (kept.is_empty(), ends_in_list) {
        (true, _) => extra,
        (false, true) => format!("{kept}\n{extra}"),
        (false, false) => format!("{kept}\n\n{extra}"),
    }))
}

#[cfg(test)]
mod tests;
