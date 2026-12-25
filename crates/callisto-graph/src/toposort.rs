use std::collections::{BTreeMap, BTreeSet, HashSet};

use callisto_model::{DepKind, PackageId, ReleasePackageId};
use michi_graph::{Graph, GraphBuilder, Order, UnknownTargets, Violation, Violations};

use crate::error::GraphError;

/// Topologically sorts `subset` by the edges `outgoing_edges` reports, counting only edges
/// whose [`DepKind`] appears in `ordering_kinds` as ordering constraints. Different callers
/// need different kinds to count: cascade/version-bump propagation only cares about
/// `Runtime`/`Build`/`Optional` (a `Dev`-only change correctly shouldn't force a consumer's
/// version to bump), while publish ordering ([`PublishWaits`]) also needs
/// `Dev`, since `cargo publish`'s own local verification build needs every declared
/// dependency — dev included — resolvable. This function has no opinion on which kinds
/// matter; the caller states it explicitly via `ordering_kinds`.
pub fn toposort_impl<F>(
    subset: &HashSet<PackageId>,
    all_packages: &[PackageId],
    ordering_kinds: &[DepKind],
    outgoing_edges: F,
) -> Result<Vec<PackageId>, GraphError>
where
    F: Fn(&PackageId) -> Vec<(PackageId, DepKind)>,
{
    let members: BTreeSet<PackageId> = subset.iter().cloned().collect();
    // Build a HashSet once so validation is O(N) rather than O(N²) slice scans.
    let all_set: std::collections::HashSet<&PackageId> = all_packages.iter().collect();
    for id in &members {
        if !all_set.contains(id) {
            return Err(GraphError::UnknownPackage {
                id: id.display_name(),
                hint: String::new(),
                path: None,
            });
        }
    }

    let dag = member_graph(&members, &outgoing_edges)
        .validate_filtered(|edge| ordering_kinds.contains(edge.kind), Order::Key)
        .map_err(|violations| GraphError::Cycle {
            cycle: cycle_of(&violations),
        })?;
    Ok(dag.keys_in_order().cloned().collect())
}

/// The members as a graph, in key order, with every edge between two members. Which edges count is chosen when the
/// graph is validated, so one graph serves cascade ordering and publish ordering.
fn member_graph<F>(members: &BTreeSet<PackageId>, outgoing_edges: &F) -> Graph<PackageId, DepKind>
where
    F: Fn(&PackageId) -> Vec<(PackageId, DepKind)>,
{
    let mut builder = GraphBuilder::<PackageId, DepKind>::with_capacity(members.len());
    for package in members {
        let node = builder.node(package.clone());
        for (dependency, kind) in outgoing_edges(package) {
            if members.contains(&dependency) {
                builder.depends_on(node, dependency, kind);
            }
        }
    }
    builder.build(UnknownTargets::Error)
}

/// One loop to show for a failed sort, each package followed by the one that depends on it and the first repeated at
/// the end. Members are distinct and every edge points at a member, so a cycle is the only thing validation reports.
fn cycle_of<K: Clone>(violations: &Violations<K>) -> Vec<K> {
    let mut cycle: Vec<K> = violations
        .iter()
        .find_map(|violation| match violation {
            Violation::Cycle(cycle) => Some(cycle.path().iter().rev().cloned().collect()),
            Violation::SelfDependency { key } => Some(vec![key.clone()]),
            _ => None,
        })
        .unwrap_or_default();
    if let Some(first) = cycle.first().cloned() {
        cycle.push(first);
    }
    cycle
}

/// Edge kinds cascade/version-bump propagation cares about: a `Dev`-only
/// dependency change correctly never forces a consumer's version to bump.
pub const CASCADE_ORDERING_KINDS: &[DepKind] = &[DepKind::Runtime, DepKind::Build, DepKind::Optional];

/// Edge kinds publish ordering cares about: cascade's kinds, plus `Dev`.
/// `cargo publish` verifies by building the packaged tarball, which needs every
/// dependency -- `[dev-dependencies]` included -- resolvable from the registry.
pub const PUBLISH_ORDERING_KINDS: &[DepKind] = &[DepKind::Runtime, DepKind::Build, DepKind::Optional, DepKind::Dev];

/// The waits between a release's distributions: each distribution's publish follows the distributions it depends on.
///
/// Built once from every dependency edge between distributions, and the cycle check, the dev edges it drops and the
/// waits it returns all come from that one graph. Mutual dev-only dependencies (cross-integration tests) are
/// legitimate, so a `Dev` edge between two distributions of the same cycle is dropped; a `Dev` edge anywhere else
/// still waits. A cycle that survives with every `Dev` edge excluded is a real `Runtime`/`Build`/`Optional` cycle and
/// fails construction with [`GraphError::Cycle`], naming the distributions' packages.
pub struct PublishWaits {
    waits: BTreeMap<ReleasePackageId, BTreeSet<ReleasePackageId>>,
}

impl PublishWaits {
    /// `distributions` pairs each distribution with its package; `edges` are `(dependent, dependency, kind)` between
    /// them. Kinds outside [`PUBLISH_ORDERING_KINDS`] do not wait.
    pub fn new(
        distributions: &BTreeMap<ReleasePackageId, PackageId>,
        edges: &[(ReleasePackageId, ReleasePackageId, DepKind)],
    ) -> Result<Self, GraphError> {
        let mut builder = GraphBuilder::<ReleasePackageId, DepKind>::with_capacity(distributions.len());
        let nodes: BTreeMap<_, _> = distributions.keys().map(|id| (id, builder.node(id.clone()))).collect();
        for (dependent, dependency, kind) in edges {
            if let Some(node) = nodes.get(dependent) {
                builder.depends_on(*node, dependency.clone(), *kind);
            }
        }
        let graph = builder.build(UnknownTargets::Error);
        graph
            .validate_filtered(|edge| CASCADE_ORDERING_KINDS.contains(edge.kind), Order::Key)
            .map_err(|violations| GraphError::Cycle {
                cycle: cycle_of(&violations)
                    .iter()
                    .filter_map(|id| distributions.get(id).cloned())
                    .collect(),
            })?;
        let dev_cycles: Vec<BTreeSet<ReleasePackageId>> = graph
            .cycles(|edge| PUBLISH_ORDERING_KINDS.contains(edge.kind), Order::Key)
            .into_iter()
            .map(|cycle| cycle.members().iter().cloned().collect())
            .collect();
        let mut waits: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for (dependent, dependency, kind) in edges {
            let dropped = *kind == DepKind::Dev
                && dev_cycles
                    .iter()
                    .any(|cycle| cycle.contains(dependent) && cycle.contains(dependency));
            if PUBLISH_ORDERING_KINDS.contains(kind) && !dropped {
                waits.entry(dependent.clone()).or_default().insert(dependency.clone());
            }
        }
        Ok(PublishWaits { waits })
    }

    /// The distributions `distribution`'s publish waits for.
    pub fn of(&self, distribution: &ReleasePackageId) -> impl Iterator<Item = &ReleasePackageId> {
        self.waits.get(distribution).into_iter().flatten()
    }
}

#[cfg(test)]
mod tests;
