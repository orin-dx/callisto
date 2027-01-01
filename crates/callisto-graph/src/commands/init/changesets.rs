//! `callisto init`'s reading of an existing Changesets `.changeset/config.json`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use callisto_model::{BranchName, Diagnostic, DiagnosticCode, DiagnosticSeverity};
use globset::GlobBuilder;
use serde_json::{Map, Value};

use super::{InitAnswers, InitFacts, Versioning};

/// One `[[fixed-group]]` or `[[linked-group]]` carried over from a Changesets config.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MigratedGroup {
    pub name: String,
    /// Qualified package ids.
    pub members: Vec<String>,
}

#[derive(Clone, Copy)]
enum ChangesetsGroupKind {
    Fixed,
    Linked,
}

impl ChangesetsGroupKind {
    fn json_key(self) -> &'static str {
        match self {
            Self::Fixed => "fixed",
            Self::Linked => "linked",
        }
    }

    fn toml_table(self) -> &'static str {
        match self {
            Self::Fixed => "fixed-group",
            Self::Linked => "linked-group",
        }
    }

    fn name_prefix(self) -> &'static str {
        match self {
            Self::Fixed => "fixed-",
            Self::Linked => "linked-",
        }
    }
}

/// What a Changesets config means for `callisto init`.
#[derive(Clone, Debug, Default)]
pub struct Migration {
    path: PathBuf,
    fixed_groups: Vec<MigratedGroup>,
    /// `fixed` members that matched no npm package.
    fixed_unmatched: Vec<String>,
    linked_groups: Vec<MigratedGroup>,
    /// `linked` members that matched no npm package.
    linked_unmatched: Vec<String>,
    /// `baseBranch`, which becomes the generated workflow's branch filter.
    pub base_branch: Option<BranchName>,
    /// Scoped npm packages that would publish as public.
    pub public_scoped: Vec<String>,
    /// One warning per key `init` does not carry over.
    pub diagnostics: Vec<Diagnostic>,
    /// Where the `access` warning sits in `diagnostics`, if it was raised.
    access_warning: Option<usize>,
}

fn config_path(root: &Path) -> PathBuf {
    root.join(".changeset/config.json")
}

/// The config's top-level object; `None` when the file is absent, unreadable, or not a JSON object.
fn read(root: &Path) -> Option<Map<String, Value>> {
    let text = std::fs::read_to_string(config_path(root)).ok()?;
    let clean = text.strip_prefix('\u{FEFF}').unwrap_or(&text);
    match serde_json::from_str(clean) {
        Ok(Value::Object(config)) => Some(config),
        _ => None,
    }
}

/// Whether `pattern` means the same to a plain glob as to Changesets' micromatch: names, `*` and `?` only.
fn is_plain(pattern: &str) -> bool {
    !pattern.contains(['!', '{', '[', '('])
}

/// The primary ids of the packages whose npm name `pattern` matches.
fn matching<'a>(pattern: &str, npm: &[(&str, &'a str)]) -> Vec<&'a str> {
    let Ok(glob) = GlobBuilder::new(pattern).literal_separator(true).build() else {
        return Vec::new();
    };
    let matcher = glob.compile_matcher();
    npm.iter()
        .filter(|(name, _)| matcher.is_match(name))
        .map(|(_, id)| *id)
        .collect()
}

fn branch(value: &Value) -> Option<BranchName> {
    BranchName::from_full_ref(&format!("refs/heads/{}", value.as_str()?))
}

fn format_unmatched(patterns: &[String]) -> String {
    if patterns.is_empty() {
        return String::new();
    }
    let formatted: Vec<String> = patterns.iter().map(|pattern| format!("`{pattern}`")).collect();
    format!(" No npm package matches {}.", formatted.join(", "))
}

/// Reads `root`'s Changesets config against the detected packages.
pub fn migrate(root: &Path, facts: &InitFacts) -> Migration {
    let Some(config) = read(root) else {
        return Migration::default();
    };
    let mut migration = Migration {
        path: config_path(root),
        ..Migration::default()
    };
    for (key, value) in &config {
        let nothing_to_drop = value.as_array().is_some_and(Vec::is_empty);
        match key.as_str() {
            "fixed" => migration.translate_groups(ChangesetsGroupKind::Fixed, value, facts),
            "linked" => migration.translate_groups(ChangesetsGroupKind::Linked, value, facts),
            "ignore" if nothing_to_drop => {}
            "ignore" => migration.warn(
                "ignore",
                "is not translated: ignored packages are still versioned and released; set `publish-to = [\"none\"]` \
                 on a package to stop its publishing",
            ),
            // `access` is checked below; `$schema` is metadata.
            "access" | "$schema" => {}
            "baseBranch" => match branch(value) {
                Some(base) => migration.base_branch = Some(base),
                None => migration.warn("baseBranch", "is not a branch name and is ignored"),
            },
            "updateInternalDependencies" => migration.warn(
                "updateInternalDependencies",
                "is not honoured; callisto always raises the ranges of dependents released with the dependency",
            ),
            other => migration.warn(other, "is not honoured; callisto has no equivalent"),
        }
    }
    // Changesets publishes scoped packages as restricted unless `access` is `public`.
    if config.get("access").and_then(Value::as_str) != Some("public") {
        migration.public_scoped = facts
            .packages
            .iter()
            .filter(|package| !package.platform && package.publishes_public_by_default())
            .filter_map(|package| Some(format!("npm/{}", package.npm_name.as_deref()?)))
            .collect();
        if !migration.public_scoped.is_empty() {
            let packages = migration.public_scoped.join(", ");
            migration.access_warning = Some(migration.diagnostics.len());
            migration.warn(
                "access",
                &format!(
                    "is restricted or absent, so Changesets would publish scoped packages privately; callisto \
                     publishes these as public: {packages}. Set `publishConfig.access` in each package.json"
                ),
            );
        }
    }
    migration
}

impl Migration {
    /// The warnings to show; a refusal over the public-access hazard leaves out its own warning, which the refusal
    /// already says.
    pub fn diagnostics_unless_refused(&self, refused: bool) -> Vec<Diagnostic> {
        self.diagnostics
            .iter()
            .enumerate()
            .filter(|(index, _)| !(refused && Some(*index) == self.access_warning))
            .map(|(_, diagnostic)| diagnostic.clone())
            .collect()
    }

    fn warn(&mut self, key: &str, message: &str) {
        self.diagnostics.push(self.warning(format!("`{key}` {message}")));
    }

    fn warning(&self, message: String) -> Diagnostic {
        Diagnostic {
            code: DiagnosticCode::ChangesetsConfigKeyDropped,
            severity: DiagnosticSeverity::Warning,
            message,
            package: None,
            path: Some(self.path.clone()),
            error_under_strict: false,
            governed_by: None,
        }
    }

    fn translate_groups(&mut self, kind: ChangesetsGroupKind, value: &Value, facts: &InitFacts) {
        let Ok(groups) = serde_json::from_value::<Vec<Vec<String>>>(value.clone()) else {
            self.warn(
                kind.json_key(),
                "is not a list of lists of package names and is not translated",
            );
            return;
        };
        // Every name in a Changesets config is an npm package name, whatever the package's primary id.
        let npm: Vec<(&str, &str)> = facts
            .packages
            .iter()
            .filter(|package| !package.platform)
            .filter_map(|package| Some((package.npm_name.as_deref()?, package.id.as_str())))
            .collect();
        let mut translated = Vec::new();
        let mut unmatched = Vec::new();
        for (index, patterns) in groups.iter().enumerate() {
            let name = format!("{}{}", kind.name_prefix(), index + 1);
            if !patterns.iter().all(|pattern| is_plain(pattern)) {
                self.hold_back(kind, &name, patterns, &npm);
                continue;
            }
            let mut members: Vec<String> = Vec::new();
            for pattern in patterns {
                let matched = matching(pattern, &npm);
                if matched.is_empty() {
                    unmatched.push(pattern.clone());
                }
                for id in matched {
                    if !members.iter().any(|member| member == id) {
                        members.push(id.to_owned());
                    }
                }
            }
            if !members.is_empty() {
                translated.push(MigratedGroup { name, members });
            }
        }
        match kind {
            ChangesetsGroupKind::Fixed => {
                self.fixed_groups = translated;
                self.fixed_unmatched = unmatched;
            }
            ChangesetsGroupKind::Linked => {
                self.linked_groups = translated;
                self.linked_unmatched = unmatched;
            }
        }
    }

    /// Warns that a group is not written, with the block to paste once its members are reviewed.
    fn hold_back(&mut self, kind: ChangesetsGroupKind, name: &str, patterns: &[String], npm: &[(&str, &str)]) {
        let excluded: Vec<&str> = patterns
            .iter()
            .filter_map(|pattern| pattern.strip_prefix('!'))
            .flat_map(|pattern| matching(pattern, npm))
            .collect();
        let included: Vec<&str> = if patterns.iter().all(|pattern| pattern.starts_with('!')) {
            npm.iter().map(|(_, id)| *id).collect()
        } else {
            patterns
                .iter()
                .filter(|pattern| !pattern.starts_with('!'))
                .flat_map(|pattern| matching(pattern, npm))
                .collect()
        };
        let mut members: Vec<&str> = Vec::new();
        for id in included.into_iter().filter(|id| !excluded.contains(id)) {
            if !members.contains(&id) {
                members.push(id);
            }
        }
        members.sort_unstable();
        let listed: Vec<String> = members.iter().map(|member| format!("\"{member}\"")).collect();
        let shown: Vec<String> = patterns.iter().map(|pattern| format!("`{pattern}`")).collect();
        self.warn(
            kind.json_key(),
            &format!(
                "group {} ({}) uses patterns that Changesets matches differently from a plain glob, so it is not \
                 written. Check these members, then paste the block into callisto.toml:\n[[{}]]\nname = \
                 \"{name}\"\nmembers = [{}]",
                name.trim_start_matches(kind.name_prefix()),
                shown.join(", "),
                kind.toml_table(),
                listed.join(", ")
            ),
        );
    }

    /// Puts the carried-over `fixed` and `linked` groups into `answers` and returns the warnings that say what became
    /// of them.
    pub fn apply_groups(&self, answers: &mut InitAnswers) -> Vec<Diagnostic> {
        let mut out = Vec::new();
        let fixed_unmatched = format_unmatched(&self.fixed_unmatched);
        let linked_unmatched = format_unmatched(&self.linked_unmatched);

        match answers.versioning {
            Versioning::Fixed => {
                if !self.fixed_groups.is_empty() || !self.fixed_unmatched.is_empty() {
                    out.push(self.warning(format!(
                        "`fixed` is not translated: `--versioning fixed` already puts every package in one \
                         group.{fixed_unmatched}"
                    )));
                }
                if !self.linked_groups.is_empty() || !self.linked_unmatched.is_empty() {
                    out.push(self.warning(format!(
                        "`linked` is not translated: `--versioning fixed` already puts every package in one \
                         group.{linked_unmatched}"
                    )));
                }
            }
            Versioning::Independent => {
                let mut claimed: BTreeSet<String> = BTreeSet::new();
                let mut keep_disjoint =
                    |kind: &str, groups: &[MigratedGroup], out: &mut Vec<Diagnostic>| -> Vec<MigratedGroup> {
                        let mut kept = Vec::new();
                        for group in groups {
                            let overlap: Vec<&str> = group
                                .members
                                .iter()
                                .map(String::as_str)
                                .filter(|member| claimed.contains(*member))
                                .collect();
                            if overlap.is_empty() {
                                claimed.extend(group.members.iter().cloned());
                                kept.push(group.clone());
                            } else {
                                out.push(self.warning(format!(
                                    "`{kind}` group `{}` overlaps an earlier group on {}, so it is not written: a \
                                     package can belong to at most one group",
                                    group.name,
                                    overlap.join(", ")
                                )));
                            }
                        }
                        kept
                    };

                let kept_fixed = keep_disjoint("fixed", &self.fixed_groups, &mut out);
                if !kept_fixed.is_empty() {
                    let names = kept_fixed
                        .iter()
                        .map(|group| group.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    answers.fixed_groups = kept_fixed;
                    out.push(self.warning(format!(
                        "`fixed` became `[[fixed-group]]` ({names}), with each glob expanded to the npm packages that \
                         exist now: add packages created later by hand.{fixed_unmatched}"
                    )));
                } else if !self.fixed_unmatched.is_empty() {
                    out.push(self.warning(format!("`fixed` is not translated.{fixed_unmatched}")));
                }

                let kept_linked = keep_disjoint("linked", &self.linked_groups, &mut out);
                if !kept_linked.is_empty() {
                    let names = kept_linked
                        .iter()
                        .map(|group| group.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ");
                    answers.linked_groups = kept_linked;
                    out.push(self.warning(format!(
                        "`linked` became `[[linked-group]]` ({names}), with each glob expanded to the npm packages that \
                         exist now: add packages created later by hand.{linked_unmatched}"
                    )));
                } else if !self.linked_unmatched.is_empty() {
                    out.push(self.warning(format!("`linked` is not translated.{linked_unmatched}")));
                }
            }
        }
        out
    }

    /// The warning for a `baseBranch` that no generated workflow consumes.
    pub fn base_branch_unused(&self) -> Option<Diagnostic> {
        let base = self.base_branch.as_ref()?;
        Some(self.warning(format!(
            "`baseBranch` `{base}` only sets the generated workflow's branch filter, and no workflow was generated; \
             run `callisto init --workflow` to generate one"
        )))
    }
}

/// `baseBranch` of `root`'s Changesets config, for a workspace that already has a `callisto.toml`.
pub fn base_branch(root: &Path) -> Option<BranchName> {
    branch(read(root)?.get("baseBranch")?)
}

#[cfg(test)]
mod tests;
