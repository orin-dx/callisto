# 15. A release below the highest version never claims `latest`

Status: Proposed

## Context

- A hotfix is versioned on a branch cut from an older tag and released while a higher version exists.
- `release` passes no dist-tag for a stable version (`npm_dist_tag` in `crates/callisto-graph/src/commands/release/derive.rs`), so npm is asked to move `latest`. npm 11 refuses that when a higher version is published (`lib/commands/publish.js`). Read, not run. Cargo may already have published by then.
- The GitHub release is published without `--latest=false`, so it may take the repository's Latest badge. Not observed.
- Merging a hotfix back before it is tagged makes the merge commit look like a release commit, which fails with E165 on every push. Reproduced on 0.25.1.

## Decision

- Whether a release may claim `latest` is derived from tags when the intent is planned. Nothing is configured or stored (ADR 3).
- A stable version lower than the highest stable tag of the same package publishes to npm under the dist-tag `release-<major>.<minor>` and creates its GitHub release with `--latest=false`.
- Every other release behaves as today. Prereleases keep their dist-tag. Cargo and PyPI need nothing.
- A hotfix is released before it is merged back. The E165 help says so when the failing commit is a merge.

## Options considered

- **A configured list of release lines with version ranges and channels, as semantic-release has** — rejected for now: configuration that a tag already answers.
- **A flag or input naming the dist-tag** — rejected: a forgotten flag fails after crates have published.
- **Detect a merge-back and skip it** — rejected: skipping a release commit on a guess can lose a release.

## Consequences

- The plan depends on all release tags being present. A checkout without them treats a hotfix as the newest release.
- `latest` never moves backwards automatically; moving it on purpose is a manual `npm dist-tag`.
- Running the release from a hotfix branch in the generated workflow is not decided here.

## Enforcement

- Tests over planned intents: a lower stable version carries the `release-` dist-tag and is not Latest; the highest version is unchanged.

## Revisit when

- Someone needs a maintenance line to have its own `latest`-like channel name, or a registry gains channels Callisto must set.

## Sources

- Hotfix rehearsal on 0.25.1 with throwaway Cargo and npm repositories and faked registries (2027-01-01).
- https://semantic-release.gitbook.io/semantic-release/usage/workflow-configuration
