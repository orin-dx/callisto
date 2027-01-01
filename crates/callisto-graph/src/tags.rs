use std::collections::BTreeMap;

use callisto_model::vcs::GitAccess;
use callisto_model::{
    rank_tags, select_last_tag, CommitSha, Diagnostic, DiagnosticCode, DiagnosticSeverity, LastTag, LastTagSelection,
    PackageId, RankedTags, TagTemplate, VersionGrammar,
};

use crate::config::ResolvedConfig;
use crate::error::GraphError;
use crate::resolver::DependencyResolver;
use crate::IdentityIndex;

/// Fetches the full, unfiltered list of every tag name in the repository.
///
/// Deliberately fetches with no pattern, so the fetch batches once across every package (see [`TagIndex::build`])
/// instead of one `git` spawn per package.
pub(crate) fn fetch_all_tags(git: &GitAccess<'_>) -> Result<Vec<String>, GraphError> {
    let tags = git.list_tags()?;
    Ok(tags.into_iter().map(|t| t.as_str().to_string()).collect())
}

/// Tag names in byte order. The tags beginning with a template's literal prefix are one contiguous run, found by binary
/// search, so matching a template does not test every tag in the repository.
struct SortedTags<'a>(Vec<&'a str>);

impl<'a> SortedTags<'a> {
    fn new(tags: &'a [String]) -> Self {
        let mut sorted: Vec<&str> = tags.iter().map(String::as_str).collect();
        sorted.sort_unstable();
        SortedTags(sorted)
    }

    /// The tags `template` may have rendered; its literal suffix is checked when each version is extracted.
    fn candidates(&self, template: &TagTemplate) -> &[&'a str] {
        let prefix = template.prefix();
        let start = self.0.partition_point(|tag| *tag < prefix);
        let run = self.0[start..].iter().take_while(|tag| tag.starts_with(prefix)).count();
        &self.0[start..start + run]
    }

    fn select(&self, template: &TagTemplate, grammar: VersionGrammar) -> Result<LastTagSelection, GraphError> {
        select_last_tag(template, grammar, self.candidates(template).iter().copied()).map_err(GraphError::from)
    }
}

/// Records each skipped-tag warning once, however many packages scan the same tags.
fn record_skipped(
    skipped: Vec<Diagnostic>,
    seen: &mut std::collections::HashSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) {
    for diagnostic in skipped {
        if seen.insert(diagnostic.message.clone()) {
            diagnostics.push(diagnostic);
        }
    }
}

/// Keeps the chosen tag and records each skipped-tag warning once, however many packages scan the same tags.
fn take_chosen(
    selection: LastTagSelection,
    seen: &mut std::collections::HashSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<LastTag> {
    record_skipped(selection.skipped, seen, diagnostics);
    selection.chosen
}

/// The revision to query `tag` by: its commit, or the tag name when its commit is unknown. History queries keyed by
/// commit let the tags of one commit share their probes.
fn rev_of(commits: &BTreeMap<String, CommitSha>, tag: &str) -> String {
    commits
        .get(tag)
        .map_or_else(|| tag.to_owned(), |commit| commit.as_str().to_owned())
}

/// The higher-versioned of two tags found for one package; `first` wins a tie.
fn newest(first: Option<LastTag>, second: Option<LastTag>) -> Option<LastTag> {
    match (first, second) {
        (Some(first), Some(second)) => {
            let newer = second
                .version
                .compare(&first.version)
                .is_ok_and(std::cmp::Ordering::is_gt);
            Some(if newer { second } else { first })
        }
        (first, second) => first.or(second),
    }
}

/// E101 when a package's default template (`{name}@{version}`) is also another package's template.
fn reject_shared_default_templates<D: DependencyResolver>(graph: &D) -> Result<(), GraphError> {
    let mut by_template: BTreeMap<String, (bool, Vec<PackageId>)> = BTreeMap::new();
    for pkg in graph.packages() {
        let tmpl = pkg
            .tag_template
            .clone()
            .unwrap_or_else(|| TagTemplate::default_for(&pkg.id));
        let (has_default, ids) = by_template.entry(tmpl.as_str()).or_default();
        *has_default |= pkg.tag_template.is_none();
        ids.push(pkg.id.clone());
    }
    match by_template
        .into_iter()
        .find(|(_, (has_default, ids))| *has_default && ids.len() > 1)
    {
        Some((template, (_, packages))) => Err(GraphError::SharedDefaultTagTemplate { template, packages }),
        None => Ok(()),
    }
}

/// The advisory for a tag a package matched by name but did not make.
fn foreign_tag_diagnostic(id: &PackageId, tag: &str) -> Diagnostic {
    Diagnostic {
        code: DiagnosticCode::TagOwnedByAnotherPackage,
        severity: DiagnosticSeverity::Info,
        message: format!(
            "tag `{tag}` was made when `{name}` named a manifest of another ecosystem, so `{id}` does not take it; if \
             this package was renamed, set `previous-tag-templates` on its `[[package]]` rule",
            name = id.name(),
            id = id.display_name(),
        ),
        package: Some(id.clone()),
        path: None,
        error_under_strict: false,
        governed_by: None,
    }
}

pub struct TagIndex {
    last: BTreeMap<PackageId, Option<LastTag>>,
    templates: BTreeMap<PackageId, TagTemplate>,
    /// Tags that match a package's default template by name but were made by another package.
    foreign: BTreeMap<PackageId, std::collections::BTreeSet<String>>,
    /// The full, unfiltered raw tag list fetched once during `build` (see
    /// `fetch_all_tags`), kept around so callers checking whether a specific
    /// tag name already exists (e.g. the unreleased-version check, once per
    /// package) can consult this in-memory set instead of re-querying `git`
    /// once per check.
    all_tags: std::collections::BTreeSet<String>,
    /// The commit each tag ends at, read with the tag names in one `git for-each-ref`.
    commits: BTreeMap<String, CommitSha>,
    pub diagnostics: Vec<Diagnostic>,
}

impl TagIndex {
    pub fn build<D: DependencyResolver>(
        git: &GitAccess<'_>,
        graph: &D,
        identity: &IdentityIndex,
        cfg: &ResolvedConfig,
    ) -> Result<Self, GraphError> {
        reject_shared_default_templates(graph)?;
        let mut last = BTreeMap::new();
        let mut templates = BTreeMap::new();
        let mut foreign: BTreeMap<PackageId, std::collections::BTreeSet<String>> = BTreeMap::new();
        let mut diagnostics = Vec::new();
        let mut seen_skipped = std::collections::HashSet::new();

        // Fetch the raw tag list exactly once for the whole build, not once
        // per package -- see `fetch_all_tags` for why.
        let listed = git.tags_with_commits()?;
        let all_tag_names: Vec<String> = listed.iter().map(|(name, _)| name.as_str().to_owned()).collect();
        let tag_commits: BTreeMap<String, CommitSha> = listed
            .into_iter()
            .filter_map(|(name, commit)| Some((name.as_str().to_owned(), commit?)))
            .collect();
        let all_tags_set: std::collections::BTreeSet<String> = all_tag_names.iter().cloned().collect();
        let all_tags = SortedTags::new(&all_tag_names);

        let mut rosters = crate::history::Rosters::new(graph, identity);
        // A bare-named package's candidates are parsed and ordered once, here, and checked below.
        let mut ranked: std::collections::HashMap<PackageId, RankedTags> = std::collections::HashMap::new();
        // The first candidate of every bare-named package is checked below; read their manifests together.
        let mut wanted = Vec::new();
        for pkg in graph.packages() {
            if pkg.tag_template.is_some() || pkg.id.ecosystem().is_some() {
                continue;
            }
            let (Some(manifest), Ok(grammar)) = (pkg.canonical_manifests().next(), pkg.version_grammar()) else {
                continue;
            };
            let tmpl = TagTemplate::default_for(&pkg.id);
            let Ok(tags) = rank_tags(&tmpl, grammar, all_tags.candidates(&tmpl).iter().copied()) else {
                continue;
            };
            if let Some(tag) = tags.ordered.first() {
                wanted.push((rev_of(&tag_commits, tag.name.as_str()), manifest.path.clone()));
            }
            ranked.insert(pkg.id.clone(), tags);
        }
        rosters.prefetch(git, &wanted);

        for pkg in graph.packages() {
            // `TagTemplate::default_for` is the source of truth and matches `release.rs`; `parse` adds git-ref legality checks that `default_for` skips.
            let tmpl = pkg
                .tag_template
                .clone()
                .unwrap_or_else(|| TagTemplate::default_for(&pkg.id));
            let grammar = pkg.version_grammar()?;
            let mut chosen = if pkg.tag_template.is_none() && pkg.id.ecosystem().is_none() {
                // A bare name is the only evidence the default template has, so a tag is the package's only if its
                // commit did not hold the name in another ecosystem.
                let tags = match ranked.remove(&pkg.id) {
                    Some(tags) => tags,
                    None => rank_tags(&tmpl, grammar, all_tags.candidates(&tmpl).iter().copied())
                        .map_err(GraphError::from)?,
                };
                record_skipped(tags.skipped, &mut seen_skipped, &mut diagnostics);
                let mut chosen = None;
                // Tags are read by commit, so the tags of one commit share its reads.
                for tag in tags.ordered {
                    let rev = rev_of(&tag_commits, tag.name.as_str());
                    // History that cannot be read is no evidence of another owner.
                    let held =
                        crate::history::may_have_held_name_at(git, &rev, pkg.id.name(), pkg, identity, &mut rosters)
                            .unwrap_or(true);
                    if held {
                        chosen = Some(tag);
                        break;
                    }
                    diagnostics.push(foreign_tag_diagnostic(&pkg.id, tag.name.as_str()));
                    foreign
                        .entry(pkg.id.clone())
                        .or_default()
                        .insert(tag.name.as_str().to_string());
                }
                chosen
            } else {
                take_chosen(all_tags.select(&tmpl, grammar)?, &mut seen_skipped, &mut diagnostics)
            };
            if chosen.is_none() {
                let native_names: Vec<_> = identity.native_names(&pkg.id).collect();
                if let Some(previous) = crate::config::resolve::resolve_package_config(&native_names, cfg)
                    .map(|package_config| package_config.previous_tag_templates.as_slice())
                {
                    for template in previous {
                        chosen = take_chosen(all_tags.select(template, grammar)?, &mut seen_skipped, &mut diagnostics);
                        if chosen.is_some() {
                            break;
                        }
                    }
                }
            }
            if chosen.is_none()
                && pkg.tag_template.is_none()
                && pkg.id.ecosystem().is_some()
                && let Ok(bare_id) = pkg.id.as_bare()
            {
                // A promoted package keeps the `{name}@` tags it made while its name was unique.
                let unqualified = TagTemplate::default_for(&bare_id);
                let same: Vec<&callisto_model::Package> = graph
                    .packages()
                    .filter(|p| p.id.ecosystem().is_some() && p.id.name() == pkg.id.name())
                    .collect();
                let mut owned = Vec::new();
                for &tag in all_tags.candidates(&unqualified) {
                    let rev = rev_of(&tag_commits, tag);
                    if crate::history::sole_owner_at(git, &rev, pkg.id.name(), &same, identity, &mut rosters)?
                        .is_some_and(|owner| owner.id == pkg.id)
                    {
                        owned.push(tag);
                    }
                }
                chosen = take_chosen(
                    select_last_tag(&unqualified, grammar, owned).map_err(GraphError::from)?,
                    &mut seen_skipped,
                    &mut diagnostics,
                );
            }
            if pkg.tag_template.is_none() && pkg.id.ecosystem().is_none() {
                // A demoted package keeps the qualified tags it made while its name was shared.
                if let Some(manifest) = pkg.canonical_manifests().next()
                    && let Ok(qualified_id) = pkg.id.with_ecosystem(manifest.ecosystem())
                {
                    let qualified = TagTemplate::default_for(&qualified_id);
                    let qualified_last = take_chosen(
                        all_tags.select(&qualified, grammar)?,
                        &mut seen_skipped,
                        &mut diagnostics,
                    );
                    chosen = newest(chosen, qualified_last);
                }
            }
            last.insert(pkg.id.clone(), chosen);
            templates.insert(pkg.id.clone(), tmpl);
        }

        Ok(TagIndex {
            last,
            templates,
            foreign,
            all_tags: all_tags_set,
            commits: tag_commits,
            diagnostics,
        })
    }

    pub fn last_tag(&self, id: &PackageId) -> Option<&LastTag> {
        self.last.get(id).and_then(|opt| opt.as_ref())
    }

    pub fn template(&self, id: &PackageId) -> &TagTemplate {
        &self.templates[id]
    }

    /// Returns whether `tag_name` is present in the raw tag list fetched
    /// during `build` -- an exact match, not a glob. Lets callers checking
    /// tag existence once per package (e.g. `derive_release_roster`)
    /// consult this in-memory set instead of shelling out to `git` again
    /// for each one.
    pub fn contains_tag(&self, tag_name: &str) -> bool {
        self.all_tags.contains(tag_name)
    }

    /// The commit `tag_name` ends at. Every tag's commit is read with the tag names when the index is built, so
    /// asking once per package costs no process; a tag that ends at something else is left to `git rev-parse`.
    pub fn commit_of(&self, git: &GitAccess<'_>, tag_name: &str) -> Result<Option<CommitSha>, GraphError> {
        if !self.all_tags.contains(tag_name) {
            return Ok(git.resolve_commit(&format!("refs/tags/{tag_name}"))?);
        }
        match self.commits.get(tag_name) {
            Some(commit) => Ok(Some(commit.clone())),
            None => Ok(git.resolve_commit(&format!("refs/tags/{tag_name}"))?),
        }
    }

    /// Whether `tag_name` exists and was made by `id`, not by another package that held the same name.
    pub fn is_tag_of(&self, id: &PackageId, tag_name: &str) -> bool {
        self.contains_tag(tag_name) && !self.foreign.get(id).is_some_and(|tags| tags.contains(tag_name))
    }

    /// Constructs an empty `TagIndex` with no packages or tags — useful in
    /// unit tests that do not exercise tag-based logic.
    pub fn empty() -> Self {
        TagIndex {
            last: BTreeMap::new(),
            templates: BTreeMap::new(),
            foreign: BTreeMap::new(),
            all_tags: std::collections::BTreeSet::new(),
            commits: BTreeMap::new(),
            diagnostics: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
