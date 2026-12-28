use callisto_model::{ManifestError, ManifestFormat};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::locate::LocateError;

/// A manifest's text without a byte-order mark, or `None` when it does not exist. A manifest that exists but
/// cannot be read is an error: membership computed from a file we could not read would admit the wrong packages.
pub(crate) fn read_root_manifest(path: &Path) -> Result<Option<String>, LocateError> {
    match callisto_model::strict_fs::read_optional(path) {
        Ok(content) => Ok(content.map(|text| match text.strip_prefix('\u{FEFF}') {
            Some(rest) => rest.to_owned(),
            None => text,
        })),
        Err(error) => Err(LocateError::ManifestReadError {
            path: path.to_path_buf(),
            message: error.to_string(),
        }),
    }
}

pub(crate) fn parse_error(path: &Path, message: String) -> LocateError {
    LocateError::ManifestParseError {
        path: path.to_path_buf(),
        message,
    }
}

fn invalid_membership(path: &Path, message: String) -> LocateError {
    LocateError::InvalidMembership {
        path: path.to_path_buf(),
        message,
    }
}

/// Compiles `entries` for the membership `key` of the manifest at `path`; a bad glob is an error, not a skipped entry.
fn compile_globs(path: &Path, key: &str, entries: &[String]) -> Result<NegatableGlobSet, LocateError> {
    build_globset(entries).map_err(|error| invalid_membership(path, format!("`{key}`: {error}")))
}

/// A [`GlobSet`] pair implementing npm/pnpm/Yarn-style workspace glob
/// negation. `globset`'s `GlobSetBuilder` has no negation concept of its
/// own -- a pattern with a leading `!` is just another literal
/// positive-match glob to it, so `!packages/excluded` compiles into a glob
/// that matches paths literally starting with the character `!`, which
/// never matches any real path. That silently no-ops the negation instead
/// of excluding anything.
///
/// A path is admitted only when it matches at least one `positive` pattern
/// and matches none of the `negative` (`!`-stripped) patterns -- mirroring
/// how npm/pnpm/Yarn actually resolve workspace globs (later patterns can
/// negate earlier ones; a leading `!` excludes). A positive-only pattern
/// list behaves exactly as a plain [`GlobSet`] would. An all-negative list
/// has an empty positive set, so `is_match` is always `false` -- there is no
/// positive baseline for the negation to carve an exclusion out of.
pub(crate) struct NegatableGlobSet {
    positive: GlobSet,
    negative: GlobSet,
}

impl NegatableGlobSet {
    pub(crate) fn is_match(&self, path: &Path) -> bool {
        self.positive.is_match(path) && !self.negative.is_match(path)
    }

    pub(crate) fn empty() -> Self {
        NegatableGlobSet {
            positive: GlobSet::empty(),
            negative: GlobSet::empty(),
        }
    }
}

/// `./packages/*` and `packages/*/` name the same directories as `packages/*`, but compiled as written they would
/// match no relative path and silently admit nothing.
fn normalize_pattern(pattern: &str) -> &str {
    let mut rest = pattern;
    while let Some(stripped) = rest.strip_prefix("./") {
        rest = stripped;
    }
    if rest.is_empty() && !pattern.is_empty() {
        return ".";
    }
    match rest.trim_end_matches('/') {
        "" => rest,
        trimmed => trimmed,
    }
}

/// Builds a [`NegatableGlobSet`] from a list of glob strings, matched with
/// `literal_separator(true)` semantics (`*` does not cross `/`; `**` does)
/// against forward-slash-normalized, workspace-relative paths. An entry
/// with a leading `!` is treated as a negative (exclusion) pattern -- see
/// [`NegatableGlobSet`].
///
/// An entry that fails to compile is an error: skipping it would leave an exclusion or a
/// member unapplied and change which packages the workspace admits.
pub(crate) fn build_globset(entries: &[String]) -> Result<NegatableGlobSet, globset::Error> {
    let mut positive = GlobSetBuilder::new();
    let mut negative = GlobSetBuilder::new();
    for entry in entries {
        let (builder, pattern) = match entry.strip_prefix('!') {
            Some(rest) => (&mut negative, rest),
            None => (&mut positive, entry.as_str()),
        };
        builder.add(
            GlobBuilder::new(normalize_pattern(pattern))
                .literal_separator(true)
                .build()?,
        );
    }
    Ok(NegatableGlobSet {
        positive: positive.build()?,
        negative: negative.build()?,
    })
}

#[cfg(test)]
mod tests;

/// Workspace-membership filter shared by Cargo's `[workspace]` and uv's
/// `[tool.uv.workspace]` -- both use the identical members/exclude
/// glob-array shape, including a root manifest that is itself both a
/// package/project and a workspace root (hybrid root). `NpmMembership`
/// deliberately does NOT go through this type: npm's shape genuinely
/// differs (JSON not TOML, no `exclude` concept, and a pnpm-workspace.yaml
/// fallback with its own precedence rules).
pub(crate) struct Membership {
    members: Option<NegatableGlobSet>,
    exclude: NegatableGlobSet,
    hybrid_root: bool,
    /// The manifest has the workspace table, even if it lists no `members`.
    declared: bool,
}

impl Membership {
    /// `rel` must be a workspace-relative, forward-slash-normalized path.
    /// `is_root` is true exactly when `rel == Path::new(".")`.
    pub(crate) fn admits(&self, rel: &Path, is_root: bool) -> bool {
        if is_root && self.hybrid_root {
            return true;
        }
        if self.exclude.is_match(rel) {
            return false;
        }
        match &self.members {
            None => true,
            Some(members) => members.is_match(rel),
        }
    }

    /// Unlike [`Self::admits`], `None` `members` (no `[workspace]` restriction present) never
    /// counts here -- only a real `members`/`exclude` glob match, or the hybrid-root case.
    pub(crate) fn admits_explicitly(&self, rel: &Path, is_root: bool) -> bool {
        if is_root && self.hybrid_root {
            return true;
        }
        match &self.members {
            Some(members) => !self.exclude.is_match(rel) && members.is_match(rel),
            None => false,
        }
    }

    /// No manifest, or a manifest that declares no workspace restriction: every directory is admitted.
    fn unrestricted() -> Self {
        Membership {
            members: None,
            exclude: NegatableGlobSet::empty(),
            hybrid_root: false,
            declared: false,
        }
    }
}

/// Parses a TOML array-of-strings item, returning `None` for any
/// other shape (bare string, table, non-string entries, etc.).
fn parse_toml_string_array(item: &toml_edit::Item) -> Option<Vec<String>> {
    let arr = item.as_array()?;
    let mut out = Vec::with_capacity(arr.len());
    for v in arr.iter() {
        out.push(v.as_str()?.to_string());
    }
    Some(out)
}

/// Describes where an ecosystem's workspace-membership table lives inside
/// its root manifest, so [`read_membership`] can walk to it generically
/// instead of each ecosystem hand-rolling the same members/exclude/
/// hybrid-root logic around a different table path.
pub(crate) struct MembershipSpec {
    /// The root manifest's file name, e.g. `Cargo.toml`.
    manifest_file_name: &'static str,
    /// Nested table keys leading to the workspace table, walked in order
    /// from the document root, e.g. `["workspace"]` for Cargo or
    /// `["tool", "uv", "workspace"]` for uv-based Python.
    table_path: &'static [&'static str],
    /// Top-level key whose co-presence with the workspace table marks a
    /// hybrid root, e.g. `"package"` for Cargo or `"project"` for Python.
    owner_key: &'static str,
}

pub(crate) const CARGO_MEMBERSHIP_SPEC: MembershipSpec = MembershipSpec {
    manifest_file_name: ManifestFormat::CargoToml.file_name(),
    table_path: &["workspace"],
    owner_key: "package",
};

pub(crate) const PYTHON_MEMBERSHIP_SPEC: MembershipSpec = MembershipSpec {
    manifest_file_name: ManifestFormat::PyprojectToml.file_name(),
    table_path: &["tool", "uv", "workspace"],
    owner_key: "project",
};

/// Reads the workspace membership declared by the root manifest.
///
/// A missing manifest, or one with no workspace table or no `members` key, restricts nothing. A manifest that cannot be
/// read or parsed, or whose `members`/`exclude` is not an array of valid globs, is an error naming the file: guessing
/// "every directory" there would turn vendored copies and excluded crates into releasable packages.
pub(crate) fn read_membership(root: &Path, spec: &MembershipSpec) -> Result<Membership, LocateError> {
    let path = root.join(spec.manifest_file_name);
    let Some(content) = read_root_manifest(&path)? else {
        return Ok(Membership::unrestricted());
    };
    let doc = content
        .parse::<toml_edit::DocumentMut>()
        .map_err(|error| parse_error(&path, error.to_string()))?;

    let mut cursor: Option<&toml_edit::Item> = doc.get(spec.table_path[0]);
    for key in &spec.table_path[1..] {
        cursor = cursor.and_then(|c| c.get(*key));
    }

    let hybrid_root = doc.get(spec.owner_key).is_some() && cursor.is_some();
    let Some(workspace) = cursor else {
        return Ok(Membership {
            members: None,
            exclude: NegatableGlobSet::empty(),
            hybrid_root,
            declared: false,
        });
    };
    let table = spec.table_path.join(".");
    if workspace.as_table_like().is_none() {
        return Err(invalid_membership(&path, format!("`{table}` must be a table")));
    }
    let globs = |key: &str| -> Result<Option<NegatableGlobSet>, LocateError> {
        let Some(item) = workspace.get(key) else {
            return Ok(None);
        };
        let full_key = format!("{table}.{key}");
        let entries = parse_toml_string_array(item)
            .ok_or_else(|| invalid_membership(&path, format!("`{full_key}` must be an array of strings")))?;
        compile_globs(&path, &full_key, &entries).map(Some)
    };
    Ok(Membership {
        members: globs("members")?,
        exclude: globs("exclude")?.unwrap_or_else(NegatableGlobSet::empty),
        hybrid_root,
        declared: true,
    })
}

pub(crate) fn read_cargo_membership(root: &Path) -> Result<Membership, LocateError> {
    read_membership(root, &CARGO_MEMBERSHIP_SPEC)
}

pub(crate) fn read_python_membership(root: &Path) -> Result<Membership, LocateError> {
    read_membership(root, &PYTHON_MEMBERSHIP_SPEC)
}

/// The membership of each workspace nested below the workspace root, keyed by its directory (`None` where the directory
/// declares no workspace), and what has been learned about Cargo workspace manifests on the way.
#[derive(Default)]
pub(crate) struct NestedMemberships {
    cargo: HashMap<PathBuf, Membership>,
    reads: callisto_manifests::WorkspaceReads,
    npm: HashMap<PathBuf, Option<NpmMembership>>,
    python: HashMap<PathBuf, Option<Membership>>,
}

/// Whether the workspaces nested below `root` admit the package of `ecosystem` at `rel`. The workspace at `root` is
/// judged by the `read_*_membership` of each ecosystem; this adds the verdict of a nearer one, which judges the package
/// by its own list. `manifest_text` is the package's own manifest.
pub(crate) fn nested_workspace_admits(
    root: &Path,
    rel: &Path,
    ecosystem: callisto_model::Ecosystem,
    manifest_text: &str,
    nested: &mut NestedMemberships,
) -> Result<bool, LocateError> {
    use callisto_model::Ecosystem;
    match ecosystem {
        Ecosystem::Cargo => nested_cargo_workspace_admits(root, rel, manifest_text, nested),
        Ecosystem::Npm => {
            let cache = &mut nested.npm;
            judged_by_nearest_declared_workspace(
                root,
                rel,
                cache,
                |dir| read_npm_membership(dir).map(|membership| membership.globs.is_some().then_some(membership)),
                |membership, within| membership.admits(within, false),
            )
        }
        Ecosystem::Pypi => {
            let cache = &mut nested.python;
            judged_by_nearest_declared_workspace(
                root,
                rel,
                cache,
                |dir| read_python_membership(dir).map(|membership| membership.declared.then_some(membership)),
                |membership, within| membership.admits(within, false),
            )
        }
    }
}

/// The nearest directory above `rel`, below `root`, whose own manifest declares a workspace judges `rel` by its list,
/// with `rel` taken relative to it. With no such directory nothing nested has an opinion.
fn judged_by_nearest_declared_workspace<M>(
    root: &Path,
    rel: &Path,
    cache: &mut HashMap<PathBuf, Option<M>>,
    read: impl Fn(&Path) -> Result<Option<M>, LocateError>,
    admits: impl Fn(&M, &Path) -> bool,
) -> Result<bool, LocateError> {
    for ancestor in rel.ancestors().skip(1) {
        if ancestor.as_os_str().is_empty() || ancestor == Path::new(".") {
            break;
        }
        if !cache.contains_key(ancestor) {
            let membership = read(&root.join(ancestor))?;
            cache.insert(ancestor.to_path_buf(), membership);
        }
        if let Some(membership) = &cache[ancestor] {
            let within = rel.strip_prefix(ancestor).unwrap_or(rel);
            return Ok(admits(membership, within));
        }
    }
    Ok(true)
}

/// Whether a Cargo workspace nested below `root` admits the package at `rel`. The workspace at `root` is judged by
/// [`read_cargo_membership`]; this adds the verdict of a nearer workspace that governs the package, which judges it by its
/// own `members` and `exclude`. A package that is itself a workspace root, or that no nested workspace governs, passes.
pub(crate) fn nested_cargo_workspace_admits(
    root: &Path,
    rel: &Path,
    manifest_text: &str,
    nested: &mut NestedMemberships,
) -> Result<bool, LocateError> {
    let manifest = rel.join("Cargo.toml");
    let located = |error: ManifestError| match error {
        ManifestError::Parse { path, message, .. } => parse_error(&root.join(path), message),
        ManifestError::Read { path, message } => LocateError::ManifestReadError {
            path: root.join(path),
            message,
        },
        other => LocateError::ManifestReadError {
            path: root.join(&manifest),
            message: other.to_string(),
        },
    };
    let document = callisto_manifests::parse_manifest(&manifest, manifest_text).map_err(located)?;
    let Some(governing) = nested
        .reads
        .enclosing(&manifest, &document, callisto_manifests::read_manifest_text(root))
        .map_err(located)?
    else {
        return Ok(true);
    };
    let governing_dir = governing.parent().unwrap_or(Path::new(""));
    // A workspace named by `package.workspace` from outside the package's own ancestry has no path to judge by.
    let Ok(within) = rel.strip_prefix(governing_dir) else {
        return Ok(true);
    };
    if governing_dir.as_os_str().is_empty() || within.as_os_str().is_empty() {
        return Ok(true);
    }
    if !nested.cargo.contains_key(governing_dir) {
        let membership = read_cargo_membership(&root.join(governing_dir))?;
        nested.cargo.insert(governing_dir.to_path_buf(), membership);
    }
    Ok(nested.cargo[governing_dir].admits(within, false))
}

pub(crate) struct NpmMembership {
    globs: Option<NegatableGlobSet>,
    hybrid_root: bool,
}

impl NpmMembership {
    /// `rel` must be a workspace-relative, forward-slash-normalized path.
    /// `is_root` is true exactly when `rel == Path::new(".")`.
    pub(crate) fn admits(&self, rel: &Path, is_root: bool) -> bool {
        if is_root && self.hybrid_root {
            return true;
        }
        match &self.globs {
            None => true,
            Some(globs) => globs.is_match(rel),
        }
    }

    /// See [`Membership::admits_explicitly`]: `None` globs never counts here.
    pub(crate) fn admits_explicitly(&self, rel: &Path, is_root: bool) -> bool {
        if is_root && self.hybrid_root {
            return true;
        }
        match &self.globs {
            Some(globs) => globs.is_match(rel),
            None => false,
        }
    }
}

/// Reads npm membership: `pnpm-workspace.yaml` `packages` when present, else `package.json` `workspaces` (an array, or
/// Yarn classic's `{ "packages": [..] }`). Like [`read_membership`], an unreadable, unparseable or wrongly shaped file
/// is an error; a missing file or a missing key restricts nothing.
pub(crate) fn read_npm_membership(root: &Path) -> Result<NpmMembership, LocateError> {
    let package_json = root.join(ManifestFormat::PackageJson.file_name());
    let manifest = match read_root_manifest(&package_json)? {
        Some(content) => {
            let value = serde_json::from_str::<serde_json::Value>(&content)
                .map_err(|error| parse_error(&package_json, error.to_string()))?;
            if !value.is_object() {
                return Err(invalid_membership(&package_json, "must be a JSON object".to_string()));
            }
            Some(value)
        }
        None => None,
    };
    let hybrid_root = manifest.as_ref().is_some_and(|value| value.get("name").is_some());

    let pnpm = root.join(crate::workspace_owner::PNPM_WORKSPACE_MANIFEST);
    if let Some(packages) = read_pnpm_packages(&pnpm)? {
        return Ok(NpmMembership {
            globs: Some(compile_globs(&pnpm, "packages", &packages)?),
            hybrid_root,
        });
    }
    let globs = match manifest.as_ref().and_then(|value| value.get("workspaces")) {
        None => None,
        Some(field) => {
            let entries = package_json_workspace_entries(field).ok_or_else(|| {
                invalid_membership(
                    &package_json,
                    "`workspaces` must be an array of strings or an object with a `packages` array of strings"
                        .to_string(),
                )
            })?;
            Some(compile_globs(&package_json, "workspaces", &entries)?)
        }
    };
    Ok(NpmMembership { globs, hybrid_root })
}

/// Whether the npm workspace in `dir` lists packages (`pnpm-workspace.yaml` `packages` or `package.json` `workspaces`).
pub(crate) fn declares_npm_workspace(dir: &Path) -> Result<bool, LocateError> {
    read_npm_membership(dir).map(|membership| membership.globs.is_some())
}

/// Whether `dir`'s `package.json` is `private` and holds an npm workspace: a container for scripts and tooling, not a
/// release unit.
pub(crate) fn is_private_workspace_root(dir: &Path) -> Result<bool, LocateError> {
    let Some(content) = read_root_manifest(&dir.join(ManifestFormat::PackageJson.file_name()))? else {
        return Ok(false);
    };
    Ok(callisto_manifests::npm_declares_private(&content) && declares_npm_workspace(dir)?)
}

/// Whether the uv workspace in `dir` is declared (`[tool.uv.workspace]` in its `pyproject.toml`).
pub(crate) fn declares_python_workspace(dir: &Path) -> Result<bool, LocateError> {
    read_python_membership(dir).map(|membership| membership.declared)
}

/// The `packages` list of `pnpm-workspace.yaml`, or `None` when the file is absent, empty, or has no `packages` key
/// (pnpm then restricts nothing).
fn read_pnpm_packages(path: &Path) -> Result<Option<Vec<String>>, LocateError> {
    let Some(content) = read_root_manifest(path)? else {
        return Ok(None);
    };
    let docs = yaml_rust2::YamlLoader::load_from_str(&content).map_err(|error| parse_error(path, error.to_string()))?;
    let Some(doc) = docs.first() else {
        return Ok(None);
    };
    if doc.is_null() {
        return Ok(None);
    }
    if doc.as_hash().is_none() {
        return Err(invalid_membership(
            path,
            "must be a mapping with a `packages` list".to_string(),
        ));
    }
    let packages = &doc["packages"];
    if packages.is_badvalue() || packages.is_null() {
        return Ok(None);
    }
    let not_strings = || invalid_membership(path, "`packages` must be a list of strings".to_string());
    packages
        .as_vec()
        .ok_or_else(not_strings)?
        .iter()
        .map(|item| item.as_str().map(str::to_owned).ok_or_else(not_strings))
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn package_json_workspace_entries(field: &serde_json::Value) -> Option<Vec<String>> {
    let list = field.as_array().or_else(|| field.get("packages")?.as_array())?;
    list.iter().map(|entry| entry.as_str().map(str::to_owned)).collect()
}
