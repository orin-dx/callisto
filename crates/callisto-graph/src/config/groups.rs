use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use callisto_model::{GroupKind, GroupName, ManifestRole, PackageId, Severity};
use serde::Deserialize;

use crate::error::{workspace_packages, ConfigError, GraphError};
use crate::identity::IdentityIndex;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GroupTable {
    pub fixed: BTreeMap<GroupName, GroupDef>,
    pub linked: BTreeMap<GroupName, GroupDef>,
    pub fixed_of: BTreeMap<PackageId, GroupName>,
    pub linked_of: BTreeMap<PackageId, GroupName>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroupDef {
    pub name: GroupName,
    pub kind: GroupKind,
    pub members: Vec<GroupMember>,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GroupMember {
    Package(PackageId),
    PlatformManifest {
        owner: PackageId,
        role: ManifestRole,
        path: PathBuf,
        name: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GroupMemberKind {
    Package,
    PlatformManifest,
}

impl GroupMember {
    pub fn kind(&self) -> GroupMemberKind {
        match self {
            GroupMember::Package(_) => GroupMemberKind::Package,
            GroupMember::PlatformManifest { .. } => GroupMemberKind::PlatformManifest,
        }
    }
}

impl GroupDef {
    pub fn members(&self, kind: GroupMemberKind) -> impl Iterator<Item = &GroupMember> {
        self.members.iter().filter(move |m| m.kind() == kind)
    }

    /// Package members only, as bare identities -- the shape every
    /// severity/target computation over a group actually needs.
    pub fn package_members(&self) -> impl Iterator<Item = &PackageId> {
        self.members(GroupMemberKind::Package).filter_map(|m| match m {
            GroupMember::Package(id) => Some(id),
            GroupMember::PlatformManifest { .. } => None,
        })
    }

    /// Highest severity among this group's package members that have an
    /// entry in `severities`, or `Severity::None` if none do. The one definition of "max severity across a
    /// group", shared by aggregate, cascade and `fixed_group_target`, so a member removed from the workspace is
    /// skipped the same way everywhere.
    pub fn max_severity(&self, severities: &BTreeMap<PackageId, Severity>) -> Severity {
        self.package_members()
            .filter_map(|id| severities.get(id).copied())
            .max()
            .unwrap_or(Severity::None)
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct RawGroupTable {
    pub fixed: Vec<RawGroup>,
    pub linked: Vec<RawGroup>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawGroup {
    pub name: GroupName,
    pub members: Vec<String>,
}

impl GroupTable {
    pub(crate) fn validate_syntactic(raw: &RawGroupTable) -> Result<(), ConfigError> {
        let members = |groups: &'_ [RawGroup]| -> Vec<(GroupName, Vec<String>)> {
            groups.iter().map(|g| (g.name.clone(), g.members.clone())).collect()
        };
        Self::validate_membership(&members(&raw.fixed), &members(&raw.linked))
    }

    /// The one membership check shared by the config path (raw member names) and
    /// [`GroupTable::try_from_groups`] (resolved package ids rendered as text).
    fn validate_membership(
        fixed: &[(GroupName, Vec<String>)],
        linked: &[(GroupName, Vec<String>)],
    ) -> Result<(), ConfigError> {
        let mut seen_names = BTreeSet::new();
        for group_list in [fixed, linked] {
            for (name, members) in group_list {
                if !seen_names.insert(name) {
                    return Err(ConfigError::DuplicateGroupName { group: name.clone() });
                }
                if members.is_empty() {
                    return Err(ConfigError::EmptyGroup { group: name.clone() });
                }
            }
        }

        // One map, filled fixed then linked: fixed members check against fixed so far, linked against linked and all fixed.
        let mut claimed: BTreeMap<&str, &GroupName> = BTreeMap::new();
        for group_list in [fixed, linked] {
            for (name, members) in group_list {
                for m in members {
                    if let Some(other) = claimed.insert(m.as_str(), name) {
                        if other == name {
                            return Err(ConfigError::DuplicateMemberInGroup {
                                group: name.clone(),
                                member: m.clone(),
                            });
                        }
                        return Err(ConfigError::ConflictingGroupNames {
                            group: name.clone(),
                            other: other.clone(),
                            member: m.clone(),
                        });
                    }
                }
            }
        }

        Ok(())
    }

    pub(crate) fn resolve(raw: &RawGroupTable, index: &IdentityIndex) -> Result<GroupTable, GraphError> {
        let mut fixed = BTreeMap::new();
        let mut linked = BTreeMap::new();
        let mut fixed_of = BTreeMap::new();
        let mut linked_of = BTreeMap::new();
        let mut claimed_by: BTreeMap<PackageId, GroupName> = BTreeMap::new();

        // One resolution loop per `GroupKind`; `claimed_by` is shared so a package claimed twice still conflicts.
        for (kind, raw_groups, groups, membership) in [
            (GroupKind::Fixed, &raw.fixed, &mut fixed, &mut fixed_of),
            (GroupKind::Linked, &raw.linked, &mut linked, &mut linked_of),
        ] {
            for rg in raw_groups {
                let mut members = Vec::new();
                for name in &rg.members {
                    // Platform manifests win: their native name also indexes to the owner, which would drop the platform membership.
                    if let Some((owner, path, role)) = index.platform().get(name) {
                        members.push(GroupMember::PlatformManifest {
                            owner: owner.clone(),
                            role: role.clone(),
                            path: path.clone(),
                            name: name.clone(),
                        });
                        continue;
                    }
                    ConfigError::require_qualified(name, &format!("group `{}` member", rg.name))
                        .map_err(GraphError::Config)?;
                    match index.resolve(name) {
                        Ok(id) => {
                            if let Some(other) = claimed_by.get(&id) {
                                // The same package under another spelling, such as its primary and secondary native names.
                                if other == &rg.name {
                                    return Err(GraphError::Config(ConfigError::DuplicateMemberInGroup {
                                        group: rg.name.clone(),
                                        member: name.clone(),
                                    }));
                                }
                                return Err(GraphError::ConflictingGroupMembership {
                                    package: id.clone(),
                                    groups: vec![other.clone(), rg.name.clone()],
                                });
                            } else {
                                claimed_by.insert(id.clone(), rg.name.clone());
                            }
                            members.push(GroupMember::Package(id.clone()));
                            membership.insert(id, rg.name.clone());
                        }
                        Err(GraphError::UnknownPackage { .. }) => {
                            return Err(GraphError::MissingGroupMember {
                                group: rg.name.clone(),
                                member: name.clone(),
                                hint: index.suggest_native(name).map_or_else(
                                    || format!(" {}", workspace_packages(index.native_ids())),
                                    |suggestion| format!(" Did you mean `{suggestion}`?"),
                                ),
                            });
                        }
                        // Ambiguous (E103) is reportable as it is.
                        Err(err) => return Err(err),
                    }
                }
                members.sort();
                groups.insert(
                    rg.name.clone(),
                    GroupDef {
                        name: rg.name.clone(),
                        kind,
                        members,
                    },
                );
            }
        }

        Ok(GroupTable {
            fixed,
            linked,
            fixed_of,
            linked_of,
        })
    }

    pub fn fixed_group_of(&self, id: &PackageId) -> Option<&GroupDef> {
        let name = self.fixed_of.get(id)?;
        self.fixed.get(name)
    }

    pub fn fixed_siblings<'a>(&'a self, id: &'a PackageId) -> impl Iterator<Item = &'a PackageId> {
        let mut sibs = Vec::new();
        if let Some(g) = self.fixed_group_of(id) {
            for m in g.members(GroupMemberKind::Package) {
                if let GroupMember::Package(pkg_id) = m
                    && pkg_id != id
                {
                    sibs.push(pkg_id);
                }
            }
        }
        sibs.into_iter()
    }

    /// Builds a table from resolved groups, rejecting an empty group, a repeated
    /// group name, and a package claimed twice, with the same errors config loading reports.
    ///
    /// # Errors
    ///
    /// [`ConfigError::DuplicateGroupName`], [`ConfigError::EmptyGroup`],
    /// [`ConfigError::DuplicateMemberInGroup`] or [`ConfigError::ConflictingGroupNames`].
    pub fn try_from_groups(fixed: Vec<GroupDef>, linked: Vec<GroupDef>) -> Result<Self, ConfigError> {
        let members = |groups: &[GroupDef]| -> Vec<(GroupName, Vec<String>)> {
            groups
                .iter()
                .map(|g| {
                    let members = g
                        .members
                        .iter()
                        .map(|member| match member {
                            GroupMember::Package(id) => id.to_string(),
                            GroupMember::PlatformManifest { name, .. } => name.clone(),
                        })
                        .collect();
                    (g.name.clone(), members)
                })
                .collect()
        };
        Self::validate_membership(&members(&fixed), &members(&linked))?;
        Ok(Self::assemble(fixed, linked))
    }

    fn assemble(fixed: Vec<GroupDef>, linked: Vec<GroupDef>) -> Self {
        let mut f_map = BTreeMap::new();
        let mut l_map = BTreeMap::new();
        let mut f_of = BTreeMap::new();
        let mut l_of = BTreeMap::new();

        for g in fixed {
            for m in g.members(GroupMemberKind::Package) {
                if let GroupMember::Package(id) = m {
                    f_of.insert(id.clone(), g.name.clone());
                }
            }
            f_map.insert(g.name.clone(), g);
        }

        for g in linked {
            for m in g.members(GroupMemberKind::Package) {
                if let GroupMember::Package(id) = m {
                    l_of.insert(id.clone(), g.name.clone());
                }
            }
            l_map.insert(g.name.clone(), g);
        }

        GroupTable {
            fixed: f_map,
            linked: l_map,
            fixed_of: f_of,
            linked_of: l_of,
        }
    }
}

#[cfg(test)]
mod tests;
