use schemars::JsonSchema;
use serde::{Deserialize, Serialize, Serializer};

use crate::identity::string_json_schema;
use crate::Ecosystem;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub enum VersionGrammar {
    SemVer,
    /// PEP 440.
    Pep440,
}

/// The parsed form, kept alongside `raw` so comparison and component access are cheap.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ParsedVersion {
    SemVer(semver::Version),
    Pep440(pep440_rs::Version),
}

/// A parsed version, tagged with the grammar it was parsed under.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Version {
    pub(crate) grammar: VersionGrammar,
    pub(crate) raw: String,
    pub(crate) parsed: ParsedVersion,
}

string_json_schema!(Version);

impl Version {
    /// Parses a native version using its owning distribution's ecosystem.
    pub fn parse_for_ecosystem(raw: &str, ecosystem: Ecosystem) -> Result<Self, VersionParseError> {
        Self::parse(raw, ecosystem.version_grammar())
    }

    pub fn parse(raw: &str, grammar: VersionGrammar) -> Result<Self, VersionParseError> {
        match grammar {
            VersionGrammar::SemVer => {
                let parsed = semver::Version::parse(raw).map_err(|e| VersionParseError {
                    raw: raw.to_string(),
                    grammar,
                    message: e.to_string(),
                })?;
                Ok(Version {
                    grammar,
                    raw: raw.to_string(),
                    parsed: ParsedVersion::SemVer(parsed),
                })
            }
            VersionGrammar::Pep440 => {
                let parsed = raw.parse::<pep440_rs::Version>().map_err(|e| VersionParseError {
                    raw: raw.to_string(),
                    grammar,
                    message: e.to_string(),
                })?;
                // PEP 440 has many spellings of one version (`1.0.0-alpha1`, `1.0.0a1`); normalize `raw` so
                // equal inputs compare and hash equal (derived Eq/Hash include `raw`). SemVer has one
                // canonical form, so the literal input is kept.
                let canonical = parsed.to_string();
                Ok(Version {
                    grammar,
                    raw: canonical,
                    parsed: ParsedVersion::Pep440(parsed),
                })
            }
        }
    }

    pub fn semver(major: u64, minor: u64, patch: u64) -> Self {
        let parsed = semver::Version::new(major, minor, patch);
        Version {
            grammar: VersionGrammar::SemVer,
            raw: parsed.to_string(),
            parsed: ParsedVersion::SemVer(parsed),
        }
    }

    pub fn grammar(&self) -> VersionGrammar {
        self.grammar
    }

    pub fn render(&self) -> &str {
        &self.raw
    }

    pub fn raw(&self) -> &str {
        &self.raw
    }

    /// The PEP 440 epoch; `0` for a version with none and for every SemVer version.
    pub fn epoch(&self) -> u64 {
        match &self.parsed {
            ParsedVersion::SemVer(_) => 0,
            ParsedVersion::Pep440(v) => v.epoch(),
        }
    }

    pub fn major(&self) -> Option<u64> {
        match &self.parsed {
            ParsedVersion::SemVer(v) => Some(v.major),
            ParsedVersion::Pep440(v) => v.release().first().copied(),
        }
    }

    pub fn minor(&self) -> Option<u64> {
        match &self.parsed {
            ParsedVersion::SemVer(v) => Some(v.minor),
            ParsedVersion::Pep440(v) => v.release().get(1).copied(),
        }
    }

    pub fn patch(&self) -> Option<u64> {
        match &self.parsed {
            ParsedVersion::SemVer(v) => Some(v.patch),
            ParsedVersion::Pep440(v) => v.release().get(2).copied(),
        }
    }

    /// Whether this version is below 1.0.0 (epoch 0 and major component 0).
    pub fn is_pre_one(&self) -> bool {
        self.epoch() == 0 && self.major() == Some(0)
    }

    pub fn is_prerelease(&self) -> bool {
        match &self.parsed {
            ParsedVersion::SemVer(v) => !v.pre.is_empty(),
            ParsedVersion::Pep440(v) => v.any_prerelease(),
        }
    }

    pub fn compare(&self, other: &Version) -> Result<std::cmp::Ordering, GrammarMismatch> {
        if self.grammar != other.grammar {
            return Err(GrammarMismatch {
                left: self.grammar,
                right: other.grammar,
            });
        }
        match (&self.parsed, &other.parsed) {
            (ParsedVersion::SemVer(a), ParsedVersion::SemVer(b)) => Ok(a.cmp(b)),
            (ParsedVersion::Pep440(a), ParsedVersion::Pep440(b)) => Ok(a.cmp(b)),
            _ => unreachable!(),
        }
    }

    pub fn partial_compare(&self, other: &Version) -> Option<std::cmp::Ordering> {
        self.compare(other).ok()
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.raw)
    }
}

impl Serialize for Version {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.render())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ParsedVersionReq {
    SemVer(Vec<semver::VersionReq>),
    Pep440(pep440_rs::VersionSpecifiers),
}

/// npm joins the comparators of one range with spaces (`>=1.0.0 <2.0.0`, `>= 1.0.0 < 2.0.0`); the `semver` crate wants
/// commas. A hyphen range of two full versions (`1.0.0 - 2.0.0`) is the pair `>=1.0.0, <=2.0.0`. `None` for a clause
/// that is a single comparator, or a hyphen range with a partial version, whose upper bound npm rounds up.
fn npm_comparators(clause: &str) -> Option<String> {
    let mut comparators: Vec<String> = Vec::new();
    let mut operator = String::new();
    let tokens: Vec<&str> = clause.split_whitespace().collect();
    if let [low, "-", high] = tokens.as_slice() {
        let full = |version: &str| Version::parse(version, VersionGrammar::SemVer).is_ok();
        return (full(low) && full(high)).then(|| format!(">={low}, <={high}"));
    }
    for token in tokens {
        // A comma already joining two comparators is not part of either.
        let token = token.trim_end_matches(',');
        if token.is_empty() {
            continue;
        }
        if token == "-" {
            return None;
        }
        if token.chars().all(|c| matches!(c, '<' | '>' | '=' | '^' | '~')) {
            operator.push_str(token);
        } else {
            comparators.push(format!("{operator}{token}"));
            operator.clear();
        }
    }
    (operator.is_empty() && comparators.len() > 1).then(|| comparators.join(", "))
}

/// Parsed version requirement.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VersionReq {
    grammar: VersionGrammar,
    ecosystem: Ecosystem,
    req: ParsedVersionReq,
    raw: String,
}

string_json_schema!(VersionReq);

impl VersionReq {
    pub fn parse(raw: &str, ecosystem: Ecosystem) -> Result<Self, VersionParseError> {
        let grammar = ecosystem.version_grammar();
        match grammar {
            VersionGrammar::SemVer => {
                let clauses = if ecosystem == Ecosystem::Npm {
                    raw.split("||").map(str::trim).collect::<Vec<_>>()
                } else {
                    vec![raw]
                };
                let mut reqs = Vec::with_capacity(clauses.len());
                for clause in clauses {
                    if clause.is_empty() {
                        return Err(VersionParseError {
                            raw: raw.to_string(),
                            grammar,
                            message: "empty npm range alternative".to_string(),
                        });
                    }
                    let normalized_clause = (ecosystem == Ecosystem::Npm)
                        .then(|| normalize_node_semver_clause(clause))
                        .flatten();
                    let clause = normalized_clause.as_deref().unwrap_or(clause);
                    let spaced = (ecosystem == Ecosystem::Npm).then(|| npm_comparators(clause)).flatten();
                    let clause = spaced.as_deref().unwrap_or(clause);
                    let normalized = if ecosystem == Ecosystem::Npm && Version::parse(clause, grammar).is_ok() {
                        format!("={clause}")
                    } else if ecosystem == Ecosystem::Npm && is_npm_partial_version(clause) {
                        format!("{clause}.x")
                    } else {
                        clause.to_owned()
                    };
                    let req = semver::VersionReq::parse(&normalized).map_err(|e| VersionParseError {
                        raw: raw.to_string(),
                        grammar,
                        message: e.to_string(),
                    })?;
                    reqs.push(req);
                }
                Ok(VersionReq {
                    grammar,
                    ecosystem,
                    req: ParsedVersionReq::SemVer(reqs),
                    raw: raw.to_string(),
                })
            }
            VersionGrammar::Pep440 => {
                let req = raw
                    .parse::<pep440_rs::VersionSpecifiers>()
                    .map_err(|e| VersionParseError {
                        raw: raw.to_string(),
                        grammar,
                        message: e.to_string(),
                    })?;
                // Normalize raw to pep440_rs's canonical rendering so equivalent specifiers compare
                // and hash equal (derived Eq/Hash include raw).
                let canonical = req.to_string();
                Ok(VersionReq {
                    grammar,
                    ecosystem,
                    req: ParsedVersionReq::Pep440(req),
                    raw: canonical,
                })
            }
        }
    }

    pub fn render(&self) -> &str {
        &self.raw
    }

    pub fn ecosystem(&self) -> Ecosystem {
        self.ecosystem
    }

    pub fn matches(&self, v: &Version) -> Result<bool, GrammarMismatch> {
        if self.grammar != v.grammar() {
            return Err(GrammarMismatch {
                left: self.grammar,
                right: v.grammar(),
            });
        }
        match (&self.req, &v.parsed) {
            (ParsedVersionReq::SemVer(reqs), ParsedVersion::SemVer(sv)) => Ok(reqs.iter().any(|req| req.matches(sv))),
            (ParsedVersionReq::Pep440(req), ParsedVersion::Pep440(pv)) => Ok(req.contains(pv)),
            _ => unreachable!(),
        }
    }
}

fn is_npm_partial_version(raw: &str) -> bool {
    raw.split('.').count() == 2
        && raw
            .split('.')
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

/// Rewrites a single node-semver clause (`v1.2.3`, `=v1.2.3`, `^v1.2.3`, `~>1.2.3`) to the form the range parser
/// knows, or returns `None` when nothing changes.
pub fn normalize_node_semver_clause(s: &str) -> Option<String> {
    let trimmed = s.trim();
    if trimmed.contains(char::is_whitespace) || trimmed.contains('|') {
        return None;
    }
    let (op, rest) = ["~>", "^", "~", ">=", ">", "<=", "<", "="]
        .iter()
        .find_map(|op| trimmed.strip_prefix(op).map(|rest| (*op, rest)))
        .unwrap_or(("", trimmed));
    let version = rest
        .strip_prefix('v')
        .filter(|after| after.starts_with(|c: char| c.is_ascii_digit()));
    let op = if op == "~>" { "~" } else { op };
    match (version, trimmed.starts_with("~>")) {
        (None, false) => None,
        (version, _) => Some(format!("{op}{}", version.unwrap_or(rest))),
    }
}

impl Serialize for VersionReq {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.render())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, miette::Diagnostic)]
#[error("`{raw}` is not a valid {grammar:?} version: {message}")]
#[diagnostic(
    code(E029),
    help("Ensure the version string strictly adheres to the {grammar:?} specification.")
)]
pub struct VersionParseError {
    pub raw: String,
    pub grammar: VersionGrammar,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error, miette::Diagnostic)]
#[error("cannot compare a {left:?} version with a {right:?} version")]
#[diagnostic(
    code(E034),
    help("All version comparisons in a cascade step must share the same version grammar.")
)]
pub struct GrammarMismatch {
    pub left: VersionGrammar,
    pub right: VersionGrammar,
}

#[cfg(test)]
mod tests;
