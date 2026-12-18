<p align="center">
  <img src="assets/callisto-logo.png" width="140" alt="Callisto Release Engine Logo" />
</p>

<h1 align="center">Contributing to Callisto</h1>

By participating in this project, you agree to abide by the [Code of Conduct](./CODE_OF_CONDUCT.md). Found a security issue? See [SECURITY.md](./SECURITY.md) instead of opening a public issue.

Agent-specific rules (invariants, fixing-bugs workflow, specs/plans, crate/license table) live in [AGENTS.md](./AGENTS.md) — this file covers human setup and PR process and does not duplicate them. How the code fits together: [ARCHITECTURE.md](./ARCHITECTURE.md) and [docs/architecture/](./docs/architecture/).

---

## Setup

- Rust toolchain: pinned in `rust-toolchain.toml`, installed via `rustup`.
- [`just`](https://github.com/casey/just): command runner for all workspace recipes.
- Cargo tools the recipes call: `cargo-nextest`, `cargo-llvm-cov`, `cargo-deny`, `cargo-machete` and `cargo-semver-checks`.
- Workflow linters `zizmor` and `actionlint`: tests that lint the workflow `callisto init` generates run them. A missing one skips the check on your machine and fails the test under CI.

```bash
git clone https://github.com/orin-dx/callisto.git
cd callisto
just hooks   # installs .git/hooks/pre-commit and pre-push
just ci      # the local part of CI; see the PR checklist for what only CI runs
```

---

## `just` recipes

| Command | Runs |
| :--- | :--- |
| `just ci` | `fmt-check lint fuzz-check doctest audit doc-check zizmor workflow-contracts coverage 90`, where `coverage 90` is the test run; the checks only CI runs are listed in the PR checklist |
| `just build` | `cargo build --workspace` |
| `just build-release` | `cargo build --release -p callisto-cli` |
| `just test` | `just nextest` (`cargo nextest run --workspace`) then `just doctest` (`cargo test --doc --workspace`); CI runs it on macOS |
| `just lint` | `cargo clippy --workspace --all-targets --locked -- -D warnings`; `unwrap()` is denied in the shipped crates outside tests |
| `just fmt-check` / `just fmt` | `cargo fmt --all -- --check` / `cargo fmt --all` |
| `just audit` | `just license-boundary` then `cargo deny check` (advisories, bans, licenses, sources); FSL is allowed only for Callisto's own FSL crates |
| `just doc-check` | `cargo doc --no-deps --workspace` with warnings as errors |
| `just coverage [threshold]` | `cargo llvm-cov nextest` over the workspace, report to `lcov.info`; `just coverage 90` is what CI's Linux `test` job and `just ci` both call, so a coverage failure always reproduces locally |
| `just coverage-per-crate [threshold]` | Same profile data, gated per crate instead of workspace-total; CI runs it blocking at 90 |
| `just machete` | Unused dependencies (`cargo machete`); CI runs it |
| `just features-boundary` | Fails if the dev-only `test-util` feature reaches the shipped `callisto-cli` build; CI runs it |
| `just check-api` | Public API compared with the published crates (`cargo semver-checks`); CI runs it on the release PR, where versions have moved |
| `just bench` | Wall time and process counts for `status`, `version --dry-run` and `release --dry-run` over generated workspaces |
| `just fuzz-check` | Compiles the fuzz targets so they cannot rot; CI runs it |
| `just zizmor` | Static security audit of workflow/action YAML, including hash-pinned actions (requires `zizmor`); runs the online audits when `GH_TOKEN` is set, as CI does |
| `just workflow-contracts` | Release-workflow policy and script tests, one commit per action, installer tests — what the CI `workflow-contracts` job runs besides actionlint |
| `just pre-commit` | `fmt-check` only — fast, runs on every local commit via the installed hook |
| `just pre-push` | `fmt-check` + `lint` — runs on every local push via the installed hook |
| `just hooks` | Installs the native `pre-commit`/`pre-push` git hooks above |
| `just clean` | `cargo clean`, removes `lcov.info` / `callisto-schema.json` |

Maintainer-only recipes not part of the normal PR loop: `mutants` (mutation testing), `fuzz` (runs a fuzz target; needs nightly and `cargo-fuzz`), `provider-fixtures`/`provider-contract` (re-capture/verify the real-provider test fixtures under `testing/fixtures/`).

A weekly workflow (`callisto-quality.yml`, also runnable by hand) fuzzes the four parser targets for ten minutes each and runs mutation testing over `callisto-model` and `callisto-manifests` in six shards. Both report and never block a merge: a crash uploads its input as an artifact, and the surviving mutants of each shard are listed in its job summary. A surviving mutant is a change that passes every test, so each one is either a missing test or dead code.

For iterating on one crate instead of the whole workspace, see AGENTS.md's scoped-iteration guidance (`cargo test -p <crate>`, one invocation at a time — never parallel cargo builds).

---

## Changesets

Non-interactive, for scripts, agents, and most contributors:

```bash
callisto add --package cargo/<crate>:<bump> --summary "..."
```

`--package` takes repeatable `ecosystem/name:severity` pairs (`none`, `patch`, `minor`, `major`).

The summary is the changelog entry users will read. Write it by the changeset rules in [AGENTS.md](AGENTS.md#changesets).

Callisto puts each summary under a version heading as one bullet. Nested bullets in the summary stay nested in the changelog.

Interactive wizard (omit `--package`/`--summary`, run from a TTY): prompts for packages, then major-bump packages, then minor-bump packages (rest default to patch), then a summary, then a confirmation preview before writing `.changeset/<slug>.md`.

```bash
cargo run --bin callisto -- add
```

---

## PR checklist

CI (`.github/workflows/callisto-ci.yml`) ends in one check to require, **`CI passed`**, which fails when any job below fails or is cancelled. A pull request or merge group that changes only `.changeset/` files and Markdown (except `docs/errors.md`) skips every job but `validate` and `release-asset-attestation`. The jobs:

- **`lint`** — `just fmt-check`, `just lint`, `just doc-check`, `just fuzz-check`, `just audit`, `just machete`, `just features-boundary`, and on the release PR `just check-api`
- **`msrv`** — `cargo hack check --rust-version --workspace --workspace-behavior=cargo --all-targets --locked` against the declared `rust-version`
- **`test`** — one instrumented run, `just coverage 90` with nextest's `ci` profile (workspace line coverage must not fall below 90%), then `just coverage-per-crate 90`, `just doctest`, the Release-PR action's binary contract test and the problem matcher test, on Linux with the local registries installed
- **`test-macos`** — `just test` with the `ci` profile and the same two contract tests, on pull requests and merge groups only
- **`test-real-tools`** — the recovery rehearsals against local npm, PyPI and Cargo registries (`just test-real-tools no`)
- **`validate`** — changeset and workspace-status validation
- **`release-asset-attestation`** — downloads the latest release's Linux asset with CI's read-only token and verifies its attestation (merge groups and pushes to main only; skipped when no release exists)
- **`workflow-contracts`** — actionlint, zizmor (online: every external action pinned to a commit hash matching its version comment), one commit per action across `.github` and the generated-workflow templates, and the release-workflow policy and script tests

The release artifact preflight (`.github/workflows/callisto-release-preflight.yml`) is separate from PR CI. It runs on pushes to main and by `workflow_dispatch`, and builds the release binary for each configured target (macOS arm64 and x64 in one job, Linux x64 gnu, arm64 gnu and x64 musl). A newer push to main cancels an older preflight.

Tests earn their place by covering a behavior, an edge case or an error state, not a line. A change that adds a diagnostic code also adds its row to [docs/errors.md](docs/errors.md); a test fails without it.

Before opening a PR: run `just ci` locally and make sure `just pre-push` is clean. `just ci` covers the format, lint, test, security and workflow-contract checks and the 90% workspace coverage. Only CI runs actionlint, `just machete`, `just features-boundary`, `just check-api`, per-crate coverage, the MSRV check, the macOS test run, the Release-PR action's binary contract test, the problem matcher test, the real-tool tests, changeset validation, the release asset attestation and the artifact preflight. Add a changeset for any user-facing change (see above). Before 1.0, a change that breaks a public Rust item in any crate needs a `minor` changeset, or `just check-api` fails on the release PR. Follow [Conventional Commits](https://www.conventionalcommits.org/) for commit messages.

## Merging to main

The `main` ruleset requires one approving review, signed commits, squash merges and every CI job passing. Merging a release PR publishes it; there is no second approval. The owner's ruleset bypass is for emergency recovery only.
