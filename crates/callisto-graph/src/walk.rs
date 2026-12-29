use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use callisto_manifests::{Manifest, OpenContext};
#[cfg(test)]
use callisto_model::ReleaseTrigger;
use callisto_model::{
    DepEdge, DepSpec, Diagnostic, DiagnosticCode, DiagnosticSeverity, Ecosystem, ManifestDecl, ManifestFormat,
    ManifestRole, NativeName, Package, PackageId, PublishTarget,
};

use crate::config::resolve::{exact_package_config, resolve_package_config};
use crate::config::{PackageMatch, ResolvedConfig};
use crate::error::GraphError;
use crate::identity::IdentityIndex;
use crate::locate::ProjectLocator;
use crate::manifest_cache::open_cached;
use crate::parallel::map_in_parallel;

/// `Path::canonicalize`, with a path that does not exist as `None`. Any other failure (a permission error, a loop) is an
/// error: reading it as "no such directory" would drop a dependency edge unseen.
fn canonical_if_present(path: &Path) -> std::io::Result<Option<PathBuf>> {
    match path.canonicalize() {
        Ok(canonical) => Ok(Some(canonical)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// The canonical directory of every admitted npm package, so a relative `workspace:../path` dependency is one lookup.
struct NpmDirIndex {
    root: PathBuf,
    packages: BTreeMap<PathBuf, PackageId>,
    by_rel_dir: HashMap<PathBuf, PathBuf>,
    resolved_targets: RefCell<HashMap<PathBuf, Option<PathBuf>>>,
}

impl NpmDirIndex {
    fn build<'a>(root: &Path, packages: impl Iterator<Item = &'a Package>) -> std::io::Result<Self> {
        let root = root.canonicalize()?;
        let mut dirs = BTreeMap::new();
        let mut by_rel_dir = HashMap::new();
        for package in packages {
            for manifest in package.canonical_manifests() {
                if manifest.ecosystem() != Ecosystem::Npm {
                    continue;
                }
                let rel_dir = manifest.path.parent().unwrap_or(Path::new(""));
                let dir = root.join(rel_dir);
                if let Some(canonical) = canonical_if_present(&dir)? {
                    dirs.entry(canonical.clone()).or_insert_with(|| package.id.clone());
                    by_rel_dir.entry(rel_dir.to_path_buf()).or_insert(canonical);
                }
            }
        }
        Ok(NpmDirIndex {
            root,
            packages: dirs,
            by_rel_dir,
            resolved_targets: RefCell::new(HashMap::new()),
        })
    }

    /// The npm package a relative path of `declaring_manifest` names, or `None` when the path leaves the workspace,
    /// does not exist, or holds no admitted npm package.
    fn lookup(&self, declaring_manifest: &Path, relative: &str) -> std::io::Result<Option<PackageId>> {
        let rel_dir = declaring_manifest.parent().unwrap_or(Path::new(""));
        let source = match self.by_rel_dir.get(rel_dir) {
            Some(canonical) => canonical.clone(),
            None => {
                let Some(canonical) = self
                    .root
                    .join(declaring_manifest)
                    .parent()
                    .map(canonical_if_present)
                    .transpose()?
                    .flatten()
                else {
                    return Ok(None);
                };
                canonical
            }
        };
        let candidate = source.join(relative);
        let target = if let Some(cached) = self.resolved_targets.borrow().get(&candidate) {
            cached.clone()
        } else {
            let resolved = canonical_if_present(&candidate)?;
            self.resolved_targets.borrow_mut().insert(candidate, resolved.clone());
            resolved
        };
        let Some(target) = target else {
            return Ok(None);
        };
        if !target.starts_with(&self.root) {
            return Ok(None);
        }
        Ok(self.packages.get(&target).cloned())
    }
}

/// An index built on first use and shared by every later lookup; a failed build stays failed, with its message.
struct LazyNpmDirIndex<'a> {
    root: &'a Path,
    index: std::cell::OnceCell<Result<NpmDirIndex, (std::io::ErrorKind, String)>>,
}

impl<'a> LazyNpmDirIndex<'a> {
    fn new(root: &'a Path) -> Self {
        LazyNpmDirIndex {
            root,
            index: std::cell::OnceCell::new(),
        }
    }

    fn lookup<'p>(
        &self,
        packages: impl Iterator<Item = &'p Package>,
        declaring_manifest: &Path,
        relative: &str,
    ) -> std::io::Result<Option<PackageId>> {
        let built = self
            .index
            .get_or_init(|| NpmDirIndex::build(self.root, packages).map_err(|error| (error.kind(), error.to_string())));
        match built {
            Ok(index) => index.lookup(declaring_manifest, relative),
            Err((kind, message)) => Err(std::io::Error::new(*kind, message.clone())),
        }
    }
}

use crate::resolver::ManifestWalkResolver;

/// A manifest the graph build could not resolve. Dropping it silently would shrink the release without a trace, so it
/// is reported as an error-level diagnostic that makes loading the workspace for planning fail.
fn unresolved(manifest: &Path, what: &str, cause: impl std::fmt::Display) -> Diagnostic {
    // `./package.json` and `package.json` are one manifest.
    let manifest: PathBuf = manifest
        .components()
        .filter(|component| !matches!(component, std::path::Component::CurDir))
        .collect();
    let manifest = manifest.as_path();
    Diagnostic {
        code: DiagnosticCode::ManifestUnresolved,
        severity: DiagnosticSeverity::Error,
        message: format!("`{}`: could not {what}: {cause}", manifest.display()),
        package: None,
        path: Some(manifest.to_path_buf()),
        escalated_by: None,
        governed_by: None,
    }
}

impl ManifestWalkResolver {
    pub fn build<L: ProjectLocator>(
        root: &Path,
        locator: &L,
        cfg: &ResolvedConfig,
        manifest_cache: &RefCell<BTreeMap<PathBuf, Arc<dyn Manifest>>>,
    ) -> Result<Self, GraphError> {
        let ctx = OpenContext::for_workspace_root(root)?;
        let mut diagnostics = Vec::new();

        let discovered = discover(root, locator, cfg, manifest_cache, &ctx, &mut diagnostics)?;
        let Identified {
            package_manifest_decls,
            index,
            unresolved,
        } = assign_identities(discovered, manifest_cache, &ctx)?;
        diagnostics.extend(unresolved);

        let packages = resolve_packages(
            package_manifest_decls,
            &index,
            cfg,
            manifest_cache,
            &ctx,
            &mut diagnostics,
        )?;

        let (edges, out_index, in_index) = build_edges(root, &packages, &index, manifest_cache, &ctx, &mut diagnostics);

        Ok(ManifestWalkResolver {
            packages,
            edges,
            out_index,
            in_index,
            index,
            diagnostics,
        })
    }
}

/// What the locator found: every project's identities by directory, and the npm platform packages attached to an
/// owner directory instead of standing as packages of their own.
struct Discovered {
    by_path: BTreeMap<PathBuf, Vec<(Ecosystem, PackageId)>>,
    attached_platforms: BTreeMap<PathBuf, (PathBuf, String, ManifestRole)>,
}

/// Each package's manifests under its final identity, and the index that resolves every name to that identity.
struct Identified {
    package_manifest_decls: BTreeMap<PackageId, (PathBuf, Vec<ManifestDecl>)>,
    index: IdentityIndex,
    /// Manifests that could not be opened while assigning identities.
    unresolved: Vec<Diagnostic>,
}

fn discover<L: ProjectLocator>(
    root: &Path,
    locator: &L,
    cfg: &ResolvedConfig,
    manifest_cache: &RefCell<BTreeMap<PathBuf, Arc<dyn Manifest>>>,
    ctx: &OpenContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<Discovered, GraphError> {
    let (located, platform_candidates) = locator.projects_and_platform_candidates()?;

    // A private npm workspace root only holds scripts and tooling; an exact `[[package]]` block makes it a package.
    let mut projects = Vec::with_capacity(located.len());
    for proj in located {
        if proj.ecosystem == Ecosystem::Npm
            && proj.path == Path::new(".")
            && exact_package_config(&[(Ecosystem::Npm, proj.id.name())], cfg).is_none()
            && crate::locate::is_private_workspace_root(root)?
        {
            crate::note::note_once(format!(
                "note: ignored private workspace root `npm/{}` (name it in [[package]] to version it)",
                proj.id.name()
            ));
            continue;
        }
        projects.push(proj);
    }

    // The locator already parsed each manifest, so reuse `proj.id`.
    let mut by_path: BTreeMap<PathBuf, Vec<(Ecosystem, PackageId)>> = BTreeMap::new();
    for proj in &projects {
        by_path
            .entry(proj.path.clone())
            .or_default()
            .push((proj.ecosystem, proj.id.clone()));
    }

    let attached_platforms = platform_owners(root, &by_path, &platform_candidates, manifest_cache, ctx, diagnostics);
    Ok(Discovered {
        by_path,
        attached_platforms,
    })
}

fn assign_identities(
    discovered: Discovered,
    manifest_cache: &RefCell<BTreeMap<PathBuf, Arc<dyn Manifest>>>,
    ctx: &OpenContext<'_>,
) -> Result<Identified, GraphError> {
    let Discovered {
        by_path,
        attached_platforms,
    } = discovered;

    // Pass 1: sort each directory's ecosystems by `primary_priority()`, verify global `NativeName` uniqueness across
    // paths (E100), and count primary names so pass 2 emits final package ids in one shot without re-keying.
    let mut native_owner: HashMap<NativeName, PathBuf> = HashMap::new();
    let mut primary_name_counts: HashMap<String, usize> = HashMap::new();
    let mut entries: Vec<(PathBuf, Vec<(Ecosystem, PackageId)>)> = Vec::with_capacity(by_path.len());

    for (rel_path, mut list) in by_path {
        if attached_platforms.contains_key(&rel_path) {
            continue;
        }
        // Explicit precedence Cargo > Npm > Pypi via `primary_priority`, not enum discriminant order.
        list.sort_by_key(|a| a.0.primary_priority());

        if let Some((eco, id)) = list.iter().find(|(eco, id)| {
            native_owner
                .get(&NativeName::new(*eco, id.name()))
                .is_some_and(|p| *p != rel_path)
        }) {
            let owner_path = native_owner[&NativeName::new(*eco, id.name())].clone();
            return Err(GraphError::DuplicatePackage {
                id: id.clone(),
                paths: vec![owner_path, rel_path],
            });
        }
        for (eco, id) in &list {
            native_owner.insert(NativeName::new(*eco, id.name()), rel_path.clone());
        }
        *primary_name_counts.entry(list[0].1.name().to_owned()).or_insert(0) += 1;
        entries.push((rel_path, list));
    }

    // Pass 2: emit final `PackageId` per directory (prefixed when primary name is shared across directories, else bare)
    // and populate `package_manifest_decls`, `index.native`, `index.platform`, and `npm_owner_by_dir` once.
    let mut package_manifest_decls: BTreeMap<PackageId, (PathBuf, Vec<ManifestDecl>)> = BTreeMap::new();
    let mut index = IdentityIndex::default();
    let mut unresolved_diags = Vec::new();
    let mut npm_owner_by_dir: HashMap<PathBuf, PackageId> = HashMap::new();

    for (rel_path, list) in entries {
        let (primary_eco, ref bare_primary) = list[0];
        let final_id = if primary_name_counts[bare_primary.name()] > 1 {
            bare_primary
                .with_ecosystem(primary_eco)
                .expect("discovered package id is valid for its primary ecosystem")
        } else {
            bare_primary.clone()
        };

        let mut decls = Vec::new();
        let mut has_npm_manifest = false;
        for (eco, id) in &list {
            let fmt = eco.canonical_manifest_format();
            let manifest_rel = rel_path.join(fmt.file_name());
            let canonical_decl = match ManifestDecl::new(manifest_rel.clone(), ManifestRole::Canonical, fmt) {
                Ok(decl) => {
                    if fmt == ManifestFormat::PackageJson {
                        has_npm_manifest = true;
                    }
                    decls.push(decl.clone());
                    Some(decl)
                }
                Err(error) => {
                    unresolved_diags.push(unresolved(&manifest_rel, "declare its manifest", error));
                    None
                }
            };
            // Napi platform packages (os + cpu) also get a Platform-role decl, reusing the cached manifest handle via `npm_role()`.
            if *eco == Ecosystem::Npm {
                let opened = canonical_decl
                    .as_ref()
                    .map(|decl| open_cached(manifest_cache, decl, ctx));
                let manifest = match opened {
                    Some(Ok(manifest)) => Some(manifest),
                    Some(Err(error)) => {
                        unresolved_diags.push(unresolved(
                            &manifest_rel,
                            "open its manifest to read its platform role",
                            error,
                        ));
                        None
                    }
                    None => None,
                };
                let role = manifest
                    .and_then(|m| m.npm_role())
                    .map(|npm_role| match npm_role {
                        callisto_manifests::NpmRole::Platform { platform, arch, abi } => {
                            ManifestRole::Platform { platform, arch, abi }
                        }
                    })
                    .unwrap_or(ManifestRole::Canonical);
                if let ManifestRole::Platform { .. } = role {
                    match ManifestDecl::new(manifest_rel.clone(), role.clone(), fmt) {
                        Ok(platform_decl) => decls.push(platform_decl),
                        Err(error) => {
                            unresolved_diags.push(unresolved(&manifest_rel, "declare its platform manifest", error));
                        }
                    }
                    // `id` is this manifest's own npm identity; config members use it as the index key, `final_id` is the owner.
                    index
                        .platform_mut()
                        .insert(id.name().to_string(), (final_id.clone(), manifest_rel, role));
                }
            }
            index
                .native_mut()
                .insert(NativeName::new(*eco, id.name()), final_id.clone());
        }

        if has_npm_manifest {
            npm_owner_by_dir.insert(rel_path.clone(), final_id.clone());
        }
        package_manifest_decls.insert(final_id, (rel_path, decls));
    }

    // Attach npm platform packages directly via the dir-to-owner map (O(1) per platform).
    for (platform_dir, (owner_dir, name, role)) in attached_platforms {
        let manifest_rel = platform_dir.join("package.json");
        let Some(owner_id) = npm_owner_by_dir.get(&owner_dir) else {
            unresolved_diags.push(unresolved(
                &manifest_rel,
                "attach it to its owner",
                format!("`{}` has no npm manifest to own it", owner_dir.display()),
            ));
            continue;
        };
        let Some((_, decls)) = package_manifest_decls.get_mut(owner_id) else {
            unresolved_diags.push(unresolved(
                &manifest_rel,
                "attach it to its owner",
                format!("`{}` has no npm manifest to own it", owner_dir.display()),
            ));
            continue;
        };
        match ManifestDecl::new(manifest_rel.clone(), role.clone(), ManifestFormat::PackageJson) {
            Ok(decl) => {
                decls.push(decl);
                index
                    .platform_mut()
                    .insert(name, (owner_id.clone(), manifest_rel, role));
            }
            Err(error) => {
                unresolved_diags.push(unresolved(&manifest_rel, "declare its platform manifest", error));
            }
        }
    }

    Ok(Identified {
        package_manifest_decls,
        index,
        unresolved: unresolved_diags,
    })
}

/// Opens the canonical manifests that `resolve_packages` is about to open one at a time, on several threads: opening
/// reads and parses the file, which is independent per manifest. One that fails to open is opened again below, which
/// reports it.
fn prewarm_manifests(
    package_manifest_decls: &BTreeMap<PackageId, (PathBuf, Vec<ManifestDecl>)>,
    manifest_cache: &RefCell<BTreeMap<PathBuf, Arc<dyn Manifest>>>,
    ctx: &OpenContext<'_>,
) {
    let wanted: Vec<&ManifestDecl> = package_manifest_decls
        .values()
        .flat_map(|(_, decls)| decls.iter())
        .filter(|decl| decl.role == ManifestRole::Canonical && !manifest_cache.borrow().contains_key(&decl.path))
        .collect();
    let opened = map_in_parallel(&wanted, |decl| callisto_manifests::open(decl, ctx));
    let mut cache = manifest_cache.borrow_mut();
    for (decl, opened) in wanted.into_iter().zip(opened) {
        if let Ok(manifest) = opened {
            cache.insert(decl.path.clone(), Arc::from(manifest));
        }
    }
}

/// Applies `[[package]]` rules, exact and glob, to each identified package, then reports rules that matched
/// nothing or matched across ecosystems.
fn resolve_packages(
    package_manifest_decls: BTreeMap<PackageId, (PathBuf, Vec<ManifestDecl>)>,
    index: &IdentityIndex,
    cfg: &ResolvedConfig,
    manifest_cache: &RefCell<BTreeMap<PathBuf, Arc<dyn Manifest>>>,
    ctx: &OpenContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Result<BTreeMap<PackageId, Package>, GraphError> {
    prewarm_manifests(&package_manifest_decls, manifest_cache, ctx);

    // A rule that matches no package is usually a typo, so track which rules matched.
    let mut package_rule_matched = vec![false; cfg.packages.len()];

    let mut packages = BTreeMap::new();
    for (id, (rel_path, decls)) in package_manifest_decls {
        let ch_path = rel_path.join("CHANGELOG.md");
        let mut publish_to = Vec::new();
        // Attached platform manifests publish as their owner's platform operations, not as targets.
        for decl in decls.iter().filter(|d| d.role == ManifestRole::Canonical) {
            match open_cached(manifest_cache, decl, ctx) {
                Ok(editor) => {
                    for target in editor.publish_targets() {
                        if target != PublishTarget::None && !publish_to.contains(&target) {
                            publish_to.push(target);
                        }
                    }
                }
                Err(error) => diagnostics.push(unresolved(
                    &decl.path,
                    "open its manifest to read its publish targets",
                    error,
                )),
            }
        }
        if publish_to.is_empty() {
            publish_to.push(PublishTarget::None);
        }

        // The ecosystems this package's manifests were found in.
        let package_ecosystems: Vec<Ecosystem> = decls.iter().map(|d| d.ecosystem()).collect();

        // The exact [[package]] rule, else the first glob rule, that configures this package.
        let native_names: Vec<(Ecosystem, &str)> = index.native_names(&id).collect();
        let active_override = resolve_package_config(&native_names, cfg);

        // Record every matching rule, even a shadowed one, for the zero-match diagnostic.
        for (idx, (rule, _)) in cfg.packages.iter().enumerate() {
            if rule.applies(&native_names) {
                package_rule_matched[idx] = true;
            }
        }

        // Single source of truth for the default: ReleaseTrigger's #[default].
        let release_trigger = active_override.and_then(|o| o.release_trigger).unwrap_or_default();

        let tag_template = active_override.and_then(|o| o.tag_template.clone());

        let changelog = if let Some(override_path) = active_override.and_then(|o| o.changelog.as_ref()) {
            Some(rel_path.join(override_path))
        } else {
            Some(ch_path)
        };

        // Reject a configured publish target whose ecosystem matches none of the package's detected ones; only here are the real manifests known.
        if let Some(override_targets) = active_override.and_then(|o| o.publish_to.as_deref()) {
            for target in override_targets {
                if let Some(target_ecosystem) = target.ecosystem()
                    && !package_ecosystems.contains(&target_ecosystem)
                {
                    return Err(GraphError::PublishTargetEcosystemMismatch {
                        package: id.clone(),
                        target: target.config_str().to_string(),
                        target_ecosystem,
                        package_ecosystems,
                    });
                }
            }
            // The override picks which targets publish; manifest-derived fields it leaves unset (npm access/registry) are kept.
            publish_to = override_targets
                .iter()
                .map(|target| {
                    let manifest_target = target
                        .ecosystem()
                        .and_then(|eco| publish_to.iter().find(|m| m.ecosystem() == Some(eco)));
                    match manifest_target {
                        Some(manifest_target) => target.clone().merge_manifest_gaps(manifest_target),
                        None => target.clone(),
                    }
                })
                .collect();
        }

        let pkg = Package {
            id: id.clone(),
            manifests: decls,
            changelog,
            release_trigger,
            publish_to,
            tag_template,
        };
        packages.insert(id, pkg);
    }

    // Advisory, not an error: a monorepo-wide rule can match nothing on a partial checkout.
    for (idx, (rule, _)) in cfg.packages.iter().enumerate() {
        if !package_rule_matched[idx] {
            let hint = match rule {
                PackageMatch::Exact(rule_id) => index.suggest_native(&rule_id.to_string()),
                PackageMatch::Glob(_) => None,
            };
            diagnostics.push(Diagnostic {
                code: DiagnosticCode::PackageRuleMatchedNothing,
                severity: DiagnosticSeverity::Warning,
                message: match hint {
                    Some(hint) => format!("[[package]] `{rule}` matched no packages; did you mean `{hint}`?"),
                    None => format!("[[package]] `{rule}` matched no packages"),
                },
                package: None,
                path: None,
                escalated_by: None,
                governed_by: None,
            });
        }
    }

    Ok(packages)
}

type EdgeIndex = BTreeMap<PackageId, Vec<usize>>;

/// One edge per dependency declaration of each canonical manifest that resolves to a workspace package.
fn build_edges(
    root: &Path,
    packages: &BTreeMap<PackageId, Package>,
    index: &IdentityIndex,
    manifest_cache: &RefCell<BTreeMap<PathBuf, Arc<dyn Manifest>>>,
    ctx: &OpenContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) -> (Vec<DepEdge>, EdgeIndex, EdgeIndex) {
    let mut edges = Vec::new();
    let mut out_index: BTreeMap<PackageId, Vec<usize>> = BTreeMap::new();
    let mut in_index: BTreeMap<PackageId, Vec<usize>> = BTreeMap::new();
    let npm_dirs = LazyNpmDirIndex::new(root);

    for pkg in packages.values() {
        for decl in &pkg.manifests {
            if decl.role != ManifestRole::Canonical {
                continue;
            }
            let m = match open_cached(manifest_cache, decl, ctx) {
                Ok(m) => m,
                Err(error) => {
                    diagnostics.push(unresolved(
                        &decl.path,
                        "open its manifest to read its dependencies",
                        error,
                    ));
                    continue;
                }
            };
            {
                for entry in m.iter_dependencies() {
                    let inherited = entry.inherited.then(|| m.inherited_dependency(&entry.name)).flatten();
                    let (spec, declaring_path) = match inherited {
                        Some(dep) => (dep.spec.clone(), dep.declared_in.to_path_buf()),
                        None => (entry.spec.clone(), decl.path.clone()),
                    };

                    let workspace_target = match &spec {
                        DepSpec::WorkspaceProtocol(workspace) => workspace.relative_path().and_then(|relative| {
                            npm_dirs
                                .lookup(packages.values(), &decl.path, relative)
                                .unwrap_or_else(|error| {
                                    diagnostics.push(unresolved(
                                        &decl.path,
                                        "resolve a relative `workspace:` dependency",
                                        error,
                                    ));
                                    None
                                })
                        }),
                        _ => None,
                    };
                    let diagnostics_before = diagnostics.len();
                    let to = match &spec {
                        DepSpec::WorkspaceProtocol(workspace) if workspace.relative_path().is_some() => {
                            workspace_target
                        }
                        _ => workspace_target.or_else(|| {
                            index
                                .resolve_native_with_fallback(decl.ecosystem(), &entry.package_name, diagnostics)
                                .cloned()
                        }),
                    };
                    if let Some(to) = to {
                        let idx = edges.len();
                        let edge = DepEdge {
                            from: pkg.id.clone(),
                            to: to.clone(),
                            name: entry.name,
                            kind: entry.kind,
                            spec,
                            from_manifest: declaring_path,
                            inherited: entry.inherited,
                            locator: entry.locator,
                        };
                        edges.push(edge);

                        out_index.entry(pkg.id.clone()).or_default().push(idx);
                        in_index.entry(to).or_default().push(idx);
                    } else if let DepSpec::WorkspaceProtocol(workspace) = &spec {
                        let relative = workspace.relative_path().is_some();
                        // A cross-ecosystem name miss already warned; one warning per reference.
                        if relative || diagnostics.len() == diagnostics_before {
                            let form = if relative { "relative " } else { "" };
                            diagnostics.push(Diagnostic {
                                code: DiagnosticCode::UnknownPackage,
                                severity: DiagnosticSeverity::Warning,
                                message: format!(
                                    "{form}pnpm workspace dependency `{}` from `{}` does not identify an admitted npm workspace member",
                                    entry.name,
                                    decl.path.display()
                                ),
                                package: Some(pkg.id.clone()),
                                path: Some(decl.path.clone()),
                                escalated_by: None,
                                governed_by: None,
                            });
                        }
                    }
                }
            }
        }
    }

    (edges, out_index, in_index)
}

/// Maps each npm-only platform package directory (`os`+`cpu`)
/// to the owner directory whose `package.json` names it in `optionalDependencies`,
/// plus the platform's own name and role. `non_members` are platform packages
/// outside the npm workspace, attachable but otherwise not discovered. A member
/// platform named by no owner, or by more than one, stays its own package with a
/// diagnostic.
fn platform_owners(
    root: &Path,
    by_path: &BTreeMap<PathBuf, Vec<(Ecosystem, PackageId)>>,
    non_members: &[callisto_model::ProjectRoot],
    manifest_cache: &RefCell<BTreeMap<PathBuf, Arc<dyn Manifest>>>,
    ctx: &OpenContext<'_>,
    diagnostics: &mut Vec<Diagnostic>,
) -> BTreeMap<PathBuf, (PathBuf, String, ManifestRole)> {
    let open_npm = |rel_path: &Path| -> Result<Arc<dyn Manifest>, Diagnostic> {
        let manifest_rel = rel_path.join("package.json");
        let decl = ManifestDecl::new(
            manifest_rel.clone(),
            ManifestRole::Canonical,
            ManifestFormat::PackageJson,
        )
        .map_err(|error| unresolved(&manifest_rel, "declare its manifest", error))?;
        open_cached(manifest_cache, &decl, ctx)
            .map_err(|error| unresolved(&manifest_rel, "open its manifest to read its platform role", error))
    };
    let platform_role = |manifest: &Arc<dyn Manifest>| match manifest.npm_role()? {
        callisto_manifests::NpmRole::Platform { platform, arch, abi } => {
            Some(ManifestRole::Platform { platform, arch, abi })
        }
    };

    let mut platforms = Vec::new();
    let mut owners_of: BTreeMap<String, Vec<PathBuf>> = BTreeMap::new();
    for (rel_path, list) in by_path {
        let Some((_, id)) = list.iter().find(|(eco, _)| *eco == Ecosystem::Npm) else {
            continue;
        };
        let manifest = match open_npm(rel_path) {
            Ok(manifest) => manifest,
            Err(problem) => {
                diagnostics.push(problem);
                continue;
            }
        };
        // A co-located platform manifest already belongs to its directory's package.
        match platform_role(&manifest) {
            Some(role) if list.len() == 1 => platforms.push((rel_path.clone(), id.name().to_string(), role, true)),
            _ => {
                for dep in manifest.iter_dependencies() {
                    if dep.kind == callisto_model::DepKind::Optional {
                        owners_of.entry(dep.name).or_default().push(rel_path.clone());
                    }
                }
            }
        }
    }
    for candidate in non_members {
        if by_path.contains_key(&candidate.path) {
            continue;
        }
        // A Cargo/Python package beside this package.json would be misattached as a bare platform manifest.
        let beside = |name: &str| callisto_model::strict_fs::exists(&root.join(&candidate.path).join(name));
        match (beside("Cargo.toml"), beside("pyproject.toml")) {
            (Ok(false), Ok(false)) => {}
            (Err(error), _) | (_, Err(error)) => {
                diagnostics.push(unresolved(
                    &candidate.path,
                    "check whether another package shares its directory",
                    error,
                ));
                continue;
            }
            _ => continue,
        }
        let role = match open_npm(&candidate.path) {
            Ok(manifest) => platform_role(&manifest),
            Err(problem) => {
                diagnostics.push(problem);
                None
            }
        };
        if let Some(role) = role {
            platforms.push((candidate.path.clone(), candidate.id.name().to_string(), role, false));
        }
    }

    let mut attached = BTreeMap::new();
    for (rel_path, name, role, member) in platforms {
        match owners_of.get(&name).map(Vec::as_slice) {
            Some([owner]) => {
                attached.insert(rel_path, (owner.clone(), name, role));
            }
            None if !member => {}
            owners => {
                let reason = match owners {
                    Some(owners) => format!(
                        "is named in the optionalDependencies of {} packages ({})",
                        owners.len(),
                        owners
                            .iter()
                            .map(|p| p.display().to_string())
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    None => "is not named in any npm package's optionalDependencies".to_string(),
                };
                diagnostics.push(Diagnostic {
                    code: DiagnosticCode::PlatformPackageWithoutOwner,
                    severity: DiagnosticSeverity::Warning,
                    message: format!(
                        "npm platform package `{name}` {reason}; {}",
                        if member {
                            "it is released as its own package instead of as a platform manifest of its owner"
                        } else {
                            "it is outside the npm workspace, so it is not released at all"
                        }
                    ),
                    package: None,
                    path: Some(rel_path.join("package.json")),
                    escalated_by: Some(callisto_model::StrictFlag::Strict),
                    governed_by: None,
                });
            }
        }
    }
    attached
}

#[cfg(test)]
mod tests;
