# How Callisto works

Callisto reads per-package changesets and native manifests (Cargo, npm/pnpm/yarn/bun, and Python/PyPI) to plan version bumps, update manifests, lockfiles, and changelogs, and coordinate publishing, Git tags, and GitHub releases.

Already using `@changesets/cli`? See [migrating from Changesets](migrating-from-changesets.md).

## 1. Day-to-day workflow

Contributors record release intent alongside code changes; Callisto handles versioning and publishing when the Release PR merges.

```sh
# 1. Record a change (interactive if --package is omitted)
callisto add --package cargo/core:minor --summary "Add streaming API"

# 2. Check pending changesets and planned bumps (including dependency cascades)
callisto status

# 3. Preview exact manifest, changelog, and changeset edits without writing files
callisto version --dry-run --diff
```

Commit the new `.changeset/*.md` file with your PR. When the PR merges to your default branch:

- Callisto's CI workflow runs `callisto version`, updates affected manifests, lockfiles, and changelogs, and opens or updates a single Release PR.
- Dependent packages bump automatically when a dependency's new version falls outside their declared requirement (configurable via `[cascade]` in `callisto.toml`), or when they share a `[[fixed-group]]` or `[[linked-group]]`. Unrelated packages in the same repo do not bump.
- A Cargo crate using `version.workspace = true` receives a literal version when bumped; `[workspace.package]` is left unchanged.
- Merging the Release PR builds and packs the packages without credentials, then publishes them in a separate `execute` job, pushes tags, and creates GitHub releases.

To run the same versioning and release steps locally instead of in CI, run `callisto version`, commit the staged changes, and run `callisto release --dry-run` followed by `callisto release`. See [releasing](releasing.md#local-release-callisto-release).

## 2. PR validation in CI

Add `.github/workflows/callisto-pr.yml` to validate `callisto.toml`, changeset syntax, and the release plan on every pull request. Pass `since: origin/main` with `fetch-depth: 0` to require a changeset whenever a PR modifies a package:

```yaml
name: Callisto Validate
on:
  pull_request:

jobs:
  validate:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      # Pin the commit SHA of the Callisto release you use, with its tag in a comment.
      - uses: orin-dx/callisto/.github/actions/callisto-validate@<sha> # callisto@X.Y.Z
        with:
          since: origin/main
```

Changes that should not trigger a release (such as tests or docs inside a package directory) satisfy `--since` with a `none` changeset:

```sh
callisto add --package cargo/core:none --summary "Refactor internal tests"
```

**Required status checks on the Release PR:** GitHub does not trigger `pull_request` workflows for PRs opened or updated by `GITHUB_TOKEN`. If your branch protection rules require status checks to pass before merging the Release PR, create a GitHub App token (or fine-grained PAT) with contents and pull-request write permissions and pass it to the `version-pr` step's `github_token` input in `.github/workflows/callisto-release.yml`.

## 3. Prereleases

Prerelease mode tags every version bump with a prerelease identifier until you exit back to stable releases:

```sh
# 1. Enter prerelease mode (writes .changeset/pre.json)
callisto pre enter beta

# 2. Record changes as usual
callisto add --package npm/my-lib:minor --summary "Preview new parser"

# 3. Cut a prerelease (e.g. 1.2.0-beta.0, then 1.2.0-beta.1 on the next changeset)
callisto version

# 4. Exit prerelease mode when ready for the stable release
callisto pre exit

# 5. Cut the final stable version (e.g. 1.2.0) consuming all cycle changesets
callisto version
```

How each target handles prereleases:

- **npm:** publishes under the prerelease tag as its dist-tag (`--tag beta`) instead of `latest`.
- **PyPI:** maps `alpha`/`a`, `beta`/`b`, and `rc`/`pre`/`preview` to PEP 440 prereleases (`1.2.0b0`); other tags become PEP 440 dev releases (`1.2.0.dev0`).
- **GitHub releases:** marks prerelease versions as GitHub prereleases.

In CI, commit `.changeset/pre.json` after `callisto pre enter <tag>` (or after `callisto pre exit`) and merge it to the default branch; the Release PR workflow automatically cuts prereleases during the cycle and the stable release once you exit.

## 4. Snapshots

Snapshots apply temporary versions for testing a branch or publishing a canary build without updating changelogs or consuming changesets:

```sh
# 1. Write throwaway snapshot versions (e.g. 0.0.0-canary-<sha> or 0.0.0.dev0+canary.<sha>)
callisto snapshot --tag canary

# 2. Publish with the ecosystem's own tool (example for npm)
npm publish --tag canary

# 3. Reset the working tree when done
git checkout -- .
```

`callisto release` refuses snapshot versions with `E169` so throwaway versions are never tagged or published through the managed release flow.

## Current support

Callisto is pre-v1. These tables describe shipped behavior.

| Ecosystem | Versioning | Publishing |
| --- | --- | --- |
| Cargo | Crate versions, dependency declarations, `Cargo.lock` | `cargo publish` |
| npm (npm, pnpm, yarn, bun) | Package versions, dependency ranges, native lockfiles | Packed by the workspace's manager; uploaded by `npm publish <tarball> --ignore-scripts` |
| Python/PyPI | Static PEP 621 or Poetry versions | `python -m build` and `twine upload` |

| Layout | Current boundary |
| --- | --- |
| Cargo product binaries | Generated CI builds discovered Cargo binary targets and attests assets. Other binary products need a manual builder workflow. |
| napi-rs platform packages | Generated CI builds configured `napi.targets` and publishes platform packages before their npm owner. |
| Co-located Cargo and Maturin | Discovery fails (`E007`); no generated Maturin workflow. |
| Custom product assets | Declare `[[release.artifact]]` slots and supply them from a manual CI builder. |

Known limits:

- Multi-registry releases are not atomic; failed runs can be retried safely and adopt completed effects.
- Cross-language dependencies are not inferred; use `[[fixed-group]]` or `[[linked-group]]` to couple packages across ecosystems.
- Go and NuGet publishers are not supported.
- For npm packages, `prepack` and `prepare` run during packing (without registry credentials), and `prepublishOnly`, `publish`, and `postpublish` do not run.

## Where it fits

Use Callisto when contributors declare release impact via changesets and a monorepo needs dependency-aware versioning across Cargo, npm, and Python. Other tools may fit better if your needs differ:

- [Changesets](https://github.com/changesets/changesets) for npm-only workspaces.
- [Knope](https://knope.tech/tutorials/releasing-multiple-packages/) for custom workflow steps.
- [Nx Release](https://nx.dev/docs/features/manage-releases) for Nx-managed monorepos.
- [Release Please](https://github.com/googleapis/release-please/blob/main/docs/design.md) for conventional-commit-only release PRs.

Next: [publishing credentials](publishing.md), [releasing and recovery](releasing.md), and [configuration reference](config.md).
