use crate::{Ecosystem, PackageId, Version, VersionGrammar};
use indexmap::IndexMap;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Which Changesets `pre.json` shape a file uses; rewrites keep the shape that was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreStateShape {
    /// `mode`, `tag`, `initialVersions` and the `changesets` id list.
    V2,
    /// `mode` and `tag` only; consumed notes live in `.changeset/pre/`.
    V3,
}

/// The shape-specific fields of a `pre.json`; v3 has no baseline and no id list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged, rename_all = "camelCase")]
pub enum PreLayout {
    #[serde(rename_all = "camelCase")]
    V2 {
        initial_versions: IndexMap<String, Version>,
        changesets: Vec<String>,
    },
    V3 {},
}

/// The wire shape of a `pre.json` for schema reports: v3 omits both trailing fields.
#[derive(JsonSchema)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
struct PreStateWire {
    mode: PreMode,
    tag: String,
    initial_versions: Option<std::collections::BTreeMap<String, Version>>,
    changesets: Option<Vec<String>>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
#[schemars(with = "PreStateWire")]
pub struct PreState {
    pub mode: PreMode,
    pub tag: String,
    #[serde(flatten)]
    pub layout: PreLayout,
    /// Keys this version of callisto does not know, kept in file order across rewrites.
    #[serde(flatten)]
    pub extra: IndexMap<String, serde_json::Value>,
}

impl PreState {
    pub fn entering(tag: impl Into<String>, initial_versions: impl IntoIterator<Item = (String, Version)>) -> Self {
        let mut map = IndexMap::new();
        for (pkg, ver) in initial_versions {
            map.entry(pkg).or_insert(ver);
        }
        Self::v2(PreMode::Pre, tag, map, Vec::new())
    }

    pub fn v2(
        mode: PreMode,
        tag: impl Into<String>,
        initial_versions: IndexMap<String, Version>,
        changesets: Vec<String>,
    ) -> Self {
        PreState {
            mode,
            tag: tag.into(),
            layout: PreLayout::V2 {
                initial_versions,
                changesets,
            },
            extra: IndexMap::new(),
        }
    }

    pub fn v3(mode: PreMode, tag: impl Into<String>) -> Self {
        PreState {
            mode,
            tag: tag.into(),
            layout: PreLayout::V3 {},
            extra: IndexMap::new(),
        }
    }

    pub fn shape(&self) -> PreStateShape {
        match self.layout {
            PreLayout::V2 { .. } => PreStateShape::V2,
            PreLayout::V3 {} => PreStateShape::V3,
        }
    }

    /// The `enter`-time baseline; `None` for v3, which records none.
    pub fn initial_versions(&self) -> Option<&IndexMap<String, Version>> {
        match &self.layout {
            PreLayout::V2 { initial_versions, .. } => Some(initial_versions),
            PreLayout::V3 {} => None,
        }
    }

    pub fn initial_versions_mut(&mut self) -> Option<&mut IndexMap<String, Version>> {
        match &mut self.layout {
            PreLayout::V2 { initial_versions, .. } => Some(initial_versions),
            PreLayout::V3 {} => None,
        }
    }

    /// Ids consumed in this cycle; `None` for v3, where retained notes live in `.changeset/pre/`.
    pub fn changesets(&self) -> Option<&Vec<String>> {
        match &self.layout {
            PreLayout::V2 { changesets, .. } => Some(changesets),
            PreLayout::V3 {} => None,
        }
    }

    pub fn changesets_mut(&mut self) -> Option<&mut Vec<String>> {
        match &mut self.layout {
            PreLayout::V2 { changesets, .. } => Some(changesets),
            PreLayout::V3 {} => None,
        }
    }

    pub fn exiting(mut self) -> Self {
        self.mode = PreMode::Exit;
        self
    }

    /// Applies each baseline owner's native grammar to the original wire spelling; unresolved entries retain their
    /// parsed value.
    pub fn resolve_initial_versions_from_raw(
        &mut self,
        raw_versions: &IndexMap<String, String>,
        mut ecosystem_for: impl FnMut(&str) -> Option<Ecosystem>,
    ) -> Result<(), PreJsonError> {
        let Some(initial_versions) = self.initial_versions_mut() else {
            return Ok(());
        };
        for (package, version) in initial_versions {
            if let Some(ecosystem) = ecosystem_for(package) {
                let raw = raw_versions.get(package).map(String::as_str).unwrap_or(version.raw());
                *version = Version::parse_for_ecosystem(raw, ecosystem).map_err(|source| {
                    PreJsonError::InvalidInitialVersion {
                        package: package.clone(),
                        raw: raw.to_string(),
                        source,
                    }
                })?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum PreMode {
    Pre,
    Exit,
}

pub fn parse_pre_json(input: &str) -> Result<PreState, PreJsonError> {
    let clean_input = input.strip_prefix('\u{FEFF}').unwrap_or(input);
    let val: serde_json::Value =
        serde_json::from_str(clean_input).map_err(|e| PreJsonError::Malformed { message: e.to_string() })?;

    let obj = val.as_object().ok_or_else(|| PreJsonError::Malformed {
        message: "expected a JSON object".to_string(),
    })?;

    let mode_val = obj.get("mode").ok_or(PreJsonError::MissingField { field: "mode" })?;
    let mode_str = mode_val
        .as_str()
        .ok_or(PreJsonError::WrongFieldType { field: "mode" })?;
    let mode = match mode_str {
        "pre" => PreMode::Pre,
        "exit" => PreMode::Exit,
        _ => {
            return Err(PreJsonError::InvalidMode {
                found: mode_str.to_string(),
            })
        }
    };

    let tag_val = obj.get("tag").ok_or(PreJsonError::MissingField { field: "tag" })?;
    let tag = tag_val
        .as_str()
        .ok_or(PreJsonError::WrongFieldType { field: "tag" })?
        .to_string();

    let layout = match (obj.get("initialVersions"), obj.get("changesets")) {
        (None, None) => PreLayout::V3 {},
        (None, Some(_)) => {
            return Err(PreJsonError::MissingField {
                field: "initialVersions",
            })
        }
        (Some(_), None) => return Err(PreJsonError::MissingField { field: "changesets" }),
        (Some(init_val), Some(cs_val)) => {
            let init_obj = init_val.as_object().ok_or(PreJsonError::WrongFieldType {
                field: "initialVersions",
            })?;
            let mut initial_versions = IndexMap::new();
            for (pkg, v_val) in init_obj {
                let v_str = v_val.as_str().ok_or(PreJsonError::WrongFieldType {
                    field: "initialVersions",
                })?;
                let ver = match PackageId::parse(pkg).ok().and_then(|id| id.ecosystem()) {
                    Some(ecosystem) => Version::parse_for_ecosystem(v_str, ecosystem),
                    // A bare key's grammar is its owner's, applied when the workspace resolves the key.
                    None => Version::parse(v_str, VersionGrammar::SemVer)
                        .or_else(|_| Version::parse(v_str, VersionGrammar::Pep440)),
                }
                .map_err(|source| PreJsonError::InvalidInitialVersion {
                    package: pkg.clone(),
                    raw: v_str.to_string(),
                    source,
                })?;
                initial_versions.insert(pkg.clone(), ver);
            }

            let cs_arr = cs_val
                .as_array()
                .ok_or(PreJsonError::WrongFieldType { field: "changesets" })?;
            let mut changesets = Vec::new();
            for (index, c_val) in cs_arr.iter().enumerate() {
                let c_str = c_val.as_str().ok_or(PreJsonError::InvalidChangesetId { index })?;
                changesets.push(c_str.to_string());
            }
            PreLayout::V2 {
                initial_versions,
                changesets,
            }
        }
    };

    let extra = obj
        .iter()
        .filter(|(key, _)| !matches!(key.as_str(), "mode" | "tag" | "initialVersions" | "changesets"))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();

    Ok(PreState {
        mode,
        tag,
        layout,
        extra,
    })
}

pub fn write_pre_json(state: &PreState) -> String {
    render_pre_json(state, "  ", &[])
}

/// Renders `state`, then reapplies `existing`'s on-disk formatting (BOM, CRLF vs LF, indent width) instead of the
/// default 2-space bare-LF shape, so a CRLF or custom-indent `pre.json` (e.g. `core.autocrlf=true`, or hand-edited)
/// is not reformatted on a `pre exit` or mid-cycle `version` rewrite.
pub fn write_pre_json_preserving(state: &PreState, existing: &str) -> String {
    let fp = PreJsonFingerprint::detect(existing);
    let order: Vec<String> =
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(existing.trim_start_matches('\u{FEFF}'))
            .map(|keys| keys.keys().cloned().collect())
            .unwrap_or_default();
    let rendered = render_pre_json(state, &fp.indent_str(), &order);
    fp.apply(&rendered)
}

/// Keys present in `order` come first, in that order, so a rewrite keeps the file's own key order.
fn render_pre_json(state: &PreState, indent_str: &str, order: &[String]) -> String {
    let mut map = IndexMap::new();
    map.insert(
        "mode".to_string(),
        serde_json::to_value(state.mode).expect("a pre mode is a JSON string"),
    );
    map.insert(
        "tag".to_string(),
        serde_json::to_value(&state.tag).expect("a tag is a JSON string"),
    );

    match &state.layout {
        PreLayout::V2 {
            initial_versions,
            changesets,
        } => {
            let mut init_map = IndexMap::new();
            for (pkg, ver) in initial_versions {
                init_map.insert(
                    pkg.clone(),
                    serde_json::to_value(ver).expect("a version is a JSON string"),
                );
            }
            map.insert(
                "initialVersions".to_string(),
                serde_json::to_value(init_map).expect("a map of strings is a JSON object"),
            );
            map.insert(
                "changesets".to_string(),
                serde_json::to_value(changesets).expect("a list of strings is a JSON array"),
            );
        }
        PreLayout::V3 {} => {}
    }
    for (key, value) in &state.extra {
        map.entry(key.clone()).or_insert_with(|| value.clone());
    }
    let mut ordered: IndexMap<String, serde_json::Value> =
        order.iter().filter_map(|key| map.shift_remove_entry(key)).collect();
    ordered.extend(map);
    let map = ordered;

    let formatter = serde_json::ser::PrettyFormatter::with_indent(indent_str.as_bytes());
    let mut buf = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut buf, formatter);
    serde::Serialize::serialize(&map, &mut serializer).expect("serializing JSON values into memory cannot fail");
    let mut out = String::from_utf8(buf).expect("serde_json writes UTF-8");
    out.push('\n');
    out
}

/// Byte-level formatting facts (BOM, CRLF, indent) `pre.json` must preserve across a rewrite.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PreJsonFingerprint {
    has_bom: bool,
    crlf: bool,
    indent: PreJsonIndent,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PreJsonIndent {
    Spaces(u8),
    Tabs,
}

impl PreJsonFingerprint {
    fn detect(content: &str) -> Self {
        let has_bom = content.starts_with('\u{FEFF}');
        let clean = content.strip_prefix('\u{FEFF}').unwrap_or(content);
        let crlf = clean.contains("\r\n");

        // The first quote-leading line is a top-level key at indent depth 1; its leading whitespace is one unit.
        let mut indent = PreJsonIndent::Spaces(2);
        for line in clean.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with('"') && line.len() > trimmed.len() {
                let leading = &line[..line.len() - trimmed.len()];
                indent = if leading.contains('\t') {
                    PreJsonIndent::Tabs
                } else {
                    PreJsonIndent::Spaces(leading.len() as u8)
                };
                break;
            }
        }

        PreJsonFingerprint { has_bom, crlf, indent }
    }

    fn indent_str(&self) -> String {
        match self.indent {
            PreJsonIndent::Tabs => "\t".to_string(),
            PreJsonIndent::Spaces(n) => " ".repeat(n as usize),
        }
    }

    /// Reapplies this fingerprint to `rendered`, a freshly-serialized body with bare-LF endings and no BOM.
    fn apply(&self, rendered: &str) -> String {
        let mut out = if self.crlf {
            rendered.replace("\r\n", "\n").replace('\n', "\r\n")
        } else {
            rendered.to_string()
        };
        if self.has_bom {
            out = format!("\u{FEFF}{out}");
        }
        out
    }
}

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
pub enum PreJsonError {
    #[error("pre.json is not a valid JSON object: {message}")]
    Malformed { message: String },

    #[error("pre.json is missing required field {field:?}")]
    MissingField { field: &'static str },

    #[error("pre.json field {field:?} has the wrong type")]
    WrongFieldType { field: &'static str },

    #[error("pre.json has mode {found:?}, expected \"pre\" or \"exit\"")]
    InvalidMode { found: String },

    #[error("pre.json initialVersions[{package:?}] = {raw:?} is not a valid version: {source}")]
    InvalidInitialVersion {
        package: String,
        raw: String,
        #[source]
        source: crate::VersionParseError,
    },

    #[error("pre.json changesets[{index}] is not a string")]
    InvalidChangesetId { index: usize },
}

#[cfg(test)]
mod tests;
