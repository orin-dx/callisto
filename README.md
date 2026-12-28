<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/brand/hero-dark.png">
    <img src="assets/brand/hero-light.png" alt="callisto, an Orin DX tool" width="360">
  </picture>
</p>

<p align="center">
  <b>Dependency-aware, changeset-driven versioning and releases for Cargo, npm, and PyPI monorepos.</b>
</p>

<p align="center">
  <a href="https://github.com/orin-dx/callisto/actions/workflows/callisto-ci.yml"><img src="https://github.com/orin-dx/callisto/actions/workflows/callisto-ci.yml/badge.svg" alt="CI" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT%20%2F%20FSL--1.1--MIT-blue.svg" alt="License" /></a>
</p>

---

Callisto turns per-package changesets into a version plan for Cargo, npm/pnpm/yarn/bun, and Python/PyPI workspaces. It reads native manifests to decide which dependents need updates, then prepares the versioned files and release operations for review.

## A change through Callisto

Suppose `service` depends on a Cargo crate `core` at `^0.2`. A contributor records a minor change to `core`:

```sh
callisto add --package cargo/core:minor --summary "Add streaming API"
callisto version --dry-run --diff
```

With the default cascade policy, the plan is:

| Package | Before | Planned change |
| --- | --- | --- |
| `core` | `0.2.0` | `0.3.0` from the changeset |
| `service` | `1.4.2`, requires `core ^0.2` | `1.4.3` from the default patch cascade; requirement updated to `^0.3` |
| Unrelated npm or Python package | Its current version | No bump just because it shares the repo |

The dependency requirement triggers the `service` bump; sharing a repo does not. Callisto does not infer arbitrary cross-language dependencies. Explicit version groups couple packages that should move together.

- `callisto version` updates affected manifests, lockfiles, and changelogs for review and commit.
- Releases publish through native tools (`cargo publish`, `npm publish <tarball> --ignore-scripts`, `twine upload`) and coordinate Git tags, GitHub releases, and binary assets. For npm, `prepack` and `prepare` run when packing without registry credentials; publish-time hooks (`prepublishOnly`, `publish`, `postpublish`) do not run.

```mermaid
%%{init: {'theme': 'base', 'flowchart': {'curve': 'basis', 'nodeSpacing': 40, 'rankSpacing': 56}, 'themeVariables': {'fontFamily': 'Inter, ui-sans-serif, system-ui, sans-serif', 'fontSize': '14px', 'lineColor': '#94a3b8', 'edgeLabelBackground': '#ffffff'}}}%%
flowchart LR
    classDef source fill:#eef2ff,stroke:#6366f1,stroke-width:1.5px,color:#1e1b4b,rx:10px,ry:10px,font-weight:600;
    classDef store fill:#f8fafc,stroke:#64748b,stroke-width:1.5px,color:#0f172a,rx:10px,ry:10px;
    classDef engine fill:#f5f3ff,stroke:#8b5cf6,stroke-width:1.5px,color:#4c1d95,rx:10px,ry:10px;
    classDef router fill:#fffbeb,stroke:#f59e0b,stroke-width:1.5px,color:#78350f,rx:10px,ry:10px,font-weight:600;
    classDef output fill:#ecfdf5,stroke:#10b981,stroke-width:1.5px,color:#064e3b,rx:10px,ry:10px,font-weight:600;

    changesets["<b>Changesets</b><br/>release intent"] --> plan["<b>Version plan</b><br/>dependency-aware"]
    manifests[("<b>Native manifests</b><br/>Cargo · npm · Python")] --> plan
    plan --> updates["<b>Version updates</b><br/>manifests · changelogs · lockfiles"]
    updates --> review{{"<b>Review and commit</b><br/>versioned state"}}
    review --> release["<b>Release</b><br/>configured operations"]
    release --> outputs(["Packages · tags · GitHub releases"])

    class changesets source
    class manifests store
    class plan,updates,release engine
    class review router
    class outputs output
```

Callisto is pre-v1. See the [workflow guide](docs/how-callisto-works.md) for day-to-day usage, [migrating from Changesets](docs/migrating-from-changesets.md) if you already use `@changesets/cli`, and [stability](docs/stability.md) for compatibility guarantees.

## Install

**proto** ([moonrepo/proto](https://moonrepo.dev/proto)), from a release binary:

```toml
# .prototools
[plugins.tools]
callisto = "https://raw.githubusercontent.com/orin-dx/callisto/main/proto/callisto.toml"
```

```bash
proto install callisto
```

**cargo**, built from source (package `callisto-cli`, binary `callisto`):

```bash
cargo install callisto-cli
```

**Release binaries**, the latest from [GitHub Releases](https://github.com/orin-dx/callisto/releases) (see the [changelog](crates/callisto-cli/CHANGELOG.md) for release notes and upgrade details):

```bash
target="$(uname -m | sed s/arm64/aarch64/)-$(uname -s | sed 's/Darwin/apple-darwin/;s/Linux/unknown-linux-gnu/')"
curl -sL "https://github.com/orin-dx/callisto/releases/latest/download/callisto-$target.tar.gz" | tar -xz
```

On a musl system such as Alpine, set `target=x86_64-unknown-linux-musl`. For a fixed version, use `releases/download/callisto@<version>/` in place of `releases/latest/download/`. Available targets: `aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu`, `x86_64-unknown-linux-musl`.

## Quick start

Run these steps in a Git repository with a GitHub `origin` remote:

1. **Initialize the workspace and CI workflow.** Detect packages and write `callisto.toml`, `.changeset/`, and `.github/workflows/callisto-release.yml`, then commit and push:

   ```bash
   callisto init
   git add callisto.toml .changeset/ .github/workflows/callisto-release.yml
   git commit -m "chore: configure callisto releases"
   git push
   ```

2. **Enable Release PR creation in GitHub.** Under **Settings -> Actions -> General**, turn on **Allow GitHub Actions to create and approve pull requests**. Protect your default branch to require pull requests and reviews (**Settings -> Rules**).

3. **Add registry secrets.** Under **Settings -> Secrets and variables -> Actions**, add the secrets for the ecosystems you publish (`CARGO_REGISTRY_TOKEN`, `NPM_TOKEN`, `PYPI_TOKEN`; see [publishing](docs/publishing.md#generated-callisto-workflows)).

4. **Record a change.** Create a changeset on a branch, open a PR, and merge it to your default branch:

   ```bash
   callisto add --package cargo/my-crate:minor --summary "Add authentication middleware"
   ```

5. **Merge the Release PR.** Callisto opens (and updates on every push) a Release PR containing version bumps, changelogs, lockfile updates, and a publish plan. Merging it publishes the packages, pushes Git tags, and creates GitHub releases.

**Releasing locally instead?** Initialize with `callisto init --no-workflow`, run `callisto version` to bump manifests, lockfiles, and changelogs, commit the staged changes, and run `callisto release --dry-run` followed by `callisto release` from a clean checkout with local registry credentials (see [releasing](docs/releasing.md#local-release-callisto-release)).

A first crates.io release requires `description` and `license` (or `license-file`) in `Cargo.toml`; Callisto stops before publishing if either is missing. Run `callisto --help` for prereleases, snapshots, CI checks, JSON output, and shell completions.

## What you get

### Versioning from changesets

- Contributors record release intent with `callisto add`, by flags or an interactive wizard. The `.changeset/*.md` files stay compatible with `@changesets/cli` ([migrating from Changesets](docs/migrating-from-changesets.md), [stability](docs/stability.md)).
- `callisto status` shows pending changesets and planned bumps. `callisto status --check --since origin/main` fails CI when a PR modifies a package that no changeset names ([workflow guide](docs/how-callisto-works.md#2-pr-validation-in-ci)).
- `callisto version --dry-run --diff` previews exact manifest, changelog, and changeset diffs before touching disk. `callisto version` applies them, refreshes lockfiles (`--no-refresh-lockfiles` skips that), and stages the result for review.
- Built-in changelog formatting (`[changelog] layout = "grouped"`, the default) adds dates, GitHub compare links, and PR `#N` links automatically without external changelog plugins ([config](docs/config.md#changelog)).
- Dependent bumps follow the `[cascade]` policy: `mode` (`out-of-range` or `always`), `bump-severity`, `peer-escalation`, and `preserve-npm-ranges` ([config](docs/config.md#cascade)).
- Mistyped package names get up to three `did you mean` suggestions, and wrong ecosystems are caught too ([errors](docs/errors.md)).

### Control over what moves together

- `[[fixed-group]]` members bump in lock-step. `[[linked-group]]` members that are releasing share the highest severity and align to the highest target version ([config](docs/config.md#fixed-group-and-linked-group)).
- `[[package]]` rules, matched by exact name or glob, override per package: `release-trigger`, `publish-to`, `tag-template`, `previous-tag-templates` for renamed packages, `changelog`, and `pre-major-inference` ([config](docs/config.md#package)).
- `[registries]` configures private or alternate Cargo, npm, and PyPI registries, each with its own `publish-timeout` and `confirm-timeout` ([config](docs/config.md#registries)).
- Unknown keys in `callisto.toml` are rejected so typos fail immediately instead of being ignored ([config](docs/config.md)).

### Beyond changesets

- `release-trigger = "auto"` infers bumps from conventional commits. `pre-major-inference` softens them for `0.y` packages with a prior release: `conservative` turns a major into a minor, and `conservative-feat` also turns a minor into a patch ([config](docs/config.md#package)).
- `callisto pre enter <tag>` and `callisto pre exit` run prerelease mode with npm dist-tags, PEP 440 prereleases, and GitHub prerelease flags ([workflow guide](docs/how-callisto-works.md#3-prereleases)).
- `callisto snapshot --tag <tag>` writes throwaway versions (such as `0.0.0-<tag>-<sha>`) without modifying changelogs or consuming changesets; `callisto release` refuses to publish snapshots (E169) ([workflow guide](docs/how-callisto-works.md#4-snapshots)).

### Releasing and CI

- The generated GitHub Actions workflow keeps one Release PR current, builds and packs release files without registry secrets, and publishes those exact files in a separate `execute` job that holds credentials ([releasing](docs/releasing.md#generated-workflows)).
- Publication follows dependency and platform order: napi-rs platform packages publish before their npm owner, and tags and GitHub releases wait for every registry publish to appear on the registry (`confirm-timeout`).
- Product binaries declared under `[release]` build per target, get GitHub build provenance attestations verified before upload, and attach to the product's GitHub release. npm provenance is enabled automatically when `NPM_CONFIG_PROVENANCE=true` ([publishing](docs/publishing.md#provenance)).
- Failed releases are safe to rerun: already-landed registry versions, tags, and GitHub releases are adopted instead of repeated, and a receipt is written only when every operation succeeds ([releasing](docs/releasing.md#emergency-recovery-runbook)).
- `callisto-validate` runs `status --check` (with optional `since: origin/main`) and `release --dry-run` on pull requests; `setup-callisto` installs Callisto in CI with verified release attestations ([install in CI](docs/install-in-ci.md)).

### Scripting and stability

- `--format json` works on every reporting command. Reports carry `schemaVersion`, `command`, and `dryRun` with camelCase fields; `callisto schema --type <report>` prints JSON Schema ([stability](docs/stability.md)).
- Exit codes: `0` success, `1` failure, `2` usage error, `130` cancelled prompt (nothing written). Under `--format json`, failures write one JSON error document to stderr and leave stdout empty. Every error has a code in [errors](docs/errors.md).
- `--dry-run` is accepted on every command and previews planned actions without writing files or publishing.

### Limits

- Cargo, npm (npm, pnpm, yarn, bun), and PyPI only.
- Cross-language dependencies are not inferred; use groups to move packages together ([workflow guide](docs/how-callisto-works.md#current-support)).
- Python versions must be static PEP 621 or Poetry. Co-located Cargo and Maturin fail discovery (E007), and Maturin gets no generated workflow ([publishing](docs/publishing.md#current-python-support-limits)).
- Generated workflows target GitHub Actions and build Cargo binaries and napi-rs addons; other binary products need a manual builder workflow ([releasing](docs/releasing.md#generated-workflows)).
- Multi-registry releases are not atomic.
- Tokenless trusted publishing (OIDC) is delegated to native `npm` and `twine` and is not yet verified against live registries ([publishing](docs/publishing.md#tokenless-trusted-publishing)).
- `callisto release` requires the workspace at the Git repository root; `status` and `version` also work in a subdirectory.
- Windows is not supported ([stability](docs/stability.md)).

## Documentation

- [How Callisto works](docs/how-callisto-works.md): day-to-day, PR validation, prerelease, and snapshot workflows.
- [Migrating from Changesets](docs/migrating-from-changesets.md): moving from `@changesets/cli` and `changesets/action`.
- [Publishing](docs/publishing.md): registry secrets, private registries, provenance, and package manager rules.
- [Releasing](docs/releasing.md): CI workflows, supported targets, local releases, and recovery runbook.
- [Configuration](docs/config.md), [errors](docs/errors.md), and [stability](docs/stability.md): references.
- [Contributing](CONTRIBUTING.md) and [security](SECURITY.md): project information.

## License

Mixed: `callisto-model` is MIT; the rest of the workspace is [FSL-1.1-MIT](LICENSE) (becomes MIT two years after each version's release).
