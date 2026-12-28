<h1 align="center">Callisto Architecture</h1>

<p align="center">Crate map, data flow, and the invariants every change must preserve.</p>

---

## Invariants

1. **Safe Rust only.** `unsafe_code = "forbid"` workspace-wide.
2. **License boundary.** `callisto-model` is MIT and must never depend on an FSL-1.1-MIT crate. Every other crate is FSL-1.1-MIT. Check with `grep -H "^license" crates/*/Cargo.toml`.
3. **Format-preserving manifest edits.** `Cargo.toml` goes through `toml_edit`'s CST. String-only `package.json` changes replace scanned literal spans in the original text; other changes keep key order and fingerprinted indentation and line endings. No regex or line-based edits to manifests.
4. **One file-write primitive, capability-gated.** `callisto_model::atomic::atomic_write` (`NamedTempFile` in the target's own directory, `fsync`, `persist` via `fs::rename`, then `fsync` the parent directory, and its parent when the call created it; a failed sync is returned unless the filesystem cannot sync a directory) is the only way file content is written; deletions and directory creation use `std::fs`. It takes `&ApplyPermit`, a token with a private field that only `ApplyPermit::granted_unless_dry_run(dry_run)` can construct, returning `None` on a dry run. A write path that forgets to check `--dry-run` has no permit to pass and fails to compile.
5. **System Git only.** All VCS reads and writes shell out to the user's `git` binary (`callisto_model::vcs`), so Callisto sees exactly the repository, config, and identity Git itself does. No embedded Git implementation.
6. **Versioning.** The four published crates version in lockstep (one fixed group). Only `callisto-cli`, its command-line interface and its JSON reports are a compatibility surface; `callisto-model`, `callisto-manifests` and `callisto-graph` are internal and may change in any release.
7. **User-facing errors are diagnosable.** Every error surfaced to a user derives `miette::Diagnostic` with a stable code and, where the fix isn't obvious from the message, `help` text. A wrapper around another crate's error (for example `GraphError::Config`) is `#[diagnostic(transparent)]` and declares no code of its own, so the inner code reaches the user. Full list: [`docs/errors.md`](docs/errors.md).
8. **Exit codes are classified by type.** A failure caused by a flag value exits 2, everything else exits 1. Each error type decides in its own `exit_kind()` (`GraphError`, `ConfigError`, `CliError`), and `ExitKind::Runtime` is the default arm, so a new error is a runtime failure until it is listed as usage.
9. **One report envelope.** Every `--format json` report is a typed `Report` written by `emit_report`, which adds `schemaVersion`, `command` and `dryRun`. The untyped JSON writer (`write_document`) is crate-private, so a command cannot print a report that bypasses the envelope.

Design decisions, with the options they rejected and why: [`docs/adr/README.md`](docs/adr/README.md).

## Crate map

```
Layer 1 (leaf)     callisto-model
Layer 2 (I/O)      callisto-manifests
Layer 3 (engine)   callisto-graph
Layer 4 (surface)  callisto-cli
Dev-only           callisto-fixtures
```

| Crate | License | Depends on | Purpose |
| :--- | :--- | :--- | :--- |
| [`callisto-model`](crates/callisto-model) | MIT | none (external: `michi-graph`) | Domain primitives (`PackageId`, `Version`, `Severity`, `Changeset`, `PreState`), `atomic_write`, `ApplyPermit`, the `CommandRunner`/`DependencyResolver` trait seams, `CredentialPolicy`, and `runner` (bounded 10 MiB pipe-draining subprocess execution); `format`: `.changeset/*.md` and `pre.json` parser/writer; `vcs`: `GitAccess`, every Git operation as a subprocess through `CommandRunner` |
| [`callisto-manifests`](crates/callisto-manifests) | FSL-1.1-MIT | model | `Manifest` trait; format-preserving Cargo/npm/PyPI manifest editors |
| [`callisto-graph`](crates/callisto-graph) | FSL-1.1-MIT | model, manifests | Dependency graph, cascade engine, version planning, release execution; `conventional`: Conventional Commit parsing and bump inference; `changelog`: Markdown changelog rendering, with `changelog::markdown` the only place Markdown is scanned; `release_preview`: the serializable view of a plan for the release PR |
| [`callisto-cli`](crates/callisto-cli) | FSL-1.1-MIT | model, manifests, graph | `clap` CLI surface, `miette` diagnostic rendering |
| [`callisto-fixtures`](crates/callisto-fixtures) | FSL-1.1-MIT | model (dev-only) | Multi-ecosystem test corpus and in-memory test doubles |

Dependencies only point down the layers (`cli` → `graph` → `manifests` → `model`). Nothing in Layer 1–3 depends on `callisto-cli`.

## Data flow

```
Workspace::load
  config::load -> config::resolve                       callisto.toml -> ResolvedConfig
  ManifestWalkResolver::build                           discover (ProjectLocator), read manifests (Manifest),
                                                        assign ids, attach platform packages, apply per-package config
  GroupTable::resolve                                   bind [[fixed-group]] / [[linked-group]] members
plan_version -> VersionPlan (in memory)
  aggregate                                             changesets + opt-in commit inference -> severity per package
  run_cascade                                           dependents (runtime, build, optional, peer; never dev), groups, pre mode
                                                        -> target version per package, with its reasons
version --emit-decision                                 derives and validates the decision in memory, before apply
version --emit-preview                                  builds the ReleasePreview (packages, merged changes, findings) from the
                                                        plan, before apply consumes the changesets it describes
apply_version_plan (needs ApplyPermit)                  CST edits -> atomic_write, changelogs
                                                       consume changesets -> native lock refresh -> git staging
version --emit-decision / --emit-preview                writes the decision and the preview files after successful apply
compose-pr-body --preview [--publish-plan]              renders the release PR body from the preview; --publish-plan adds the
                                                        outcome of plan_workspace_release_offline on the versioned tree for
                                                        exactly the packages the preview bumps (never observes a registry)
release                                                 decision -> intent -> envelope -> execute_release -> receipt
  per operation                                         observe provider -> adopt, or perform and confirm
```

Package ordering, cycle reports and release-operation readiness all run on `michi-graph` (validation reports every problem at once; edge kinds are chosen per validation). Git access goes through `GitAccess` (`callisto_model::vcs`). Reads that cover every package are batched or run side by side, so a command's cost does not grow by a process or a round trip per package ([release](docs/architecture/release.md) lists them; `just bench` measures them).

Depth:

- [`docs/architecture/identity.md`](docs/architecture/identity.md): package ids, bare-name matching, config rule specificity, workspace loading, platform packages.
- [`docs/architecture/versioning.md`](docs/architecture/versioning.md): plan and apply, file-level idempotence and interrupted-command limits, the release preview and the Markdown module.
- [`docs/architecture/release.md`](docs/architecture/release.md): release terms, the two routes, run envelope, observation and proof tokens, the transition table, verification tiers.
- [`docs/architecture/wire-compat.md`](docs/architecture/wire-compat.md): the version each release document writes and reads, what a reader does with another, and the known gaps.

## Extension seams

Four traits decouple the engine from platform I/O (`callisto-model::exec`, `callisto-model::discovery`, `callisto-manifests`, `callisto-graph::locate`):

- `ProjectLocator` — enumerates workspace project roots.
- `CommandRunner` — runs a subprocess. `run_with_timeout`'s default implementation ignores the timeout; the CLI's runner enforces it, so a hung publish command cannot block forever.
- `Manifest` — per-ecosystem read/write. Mutations only touch the in-memory CST; nothing reaches disk until `persist(&ApplyPermit)`, so one open manifest can take several mutations before one write.
- `DependencyResolver` — supplies graph nodes and edges; `ManifestWalkResolver` is the only current implementation.

## Current boundaries and planned changes

`PackageId` is a flexible selector/display form; `PackageKey` is a directory locator; `ReleasePackageId` is a canonical ecosystem-qualified distribution identity. A directory can own several canonical manifests, but the current package model requires one version grammar. Registry version observations alone do not establish identical package bytes. CI can seal a Python file set in the artifact manifest and verify each file on execution.

Remaining v1 work is in [`docs/projects/ROAD-TO-V1.md`](docs/projects/ROAD-TO-V1.md). The canonical-identity and polyglot model is in [`docs/architecture/polyglot-v1.md`](docs/architecture/polyglot-v1.md); only the parts it marks as design are not implemented, and none is an extension seam. The existing dependency graph and release-operation DAG remain the basis of the plan.

## Not covered here

- Release lifecycle, CI plan/build/execute, recovery: [`docs/releasing.md`](docs/releasing.md).
- Registry authentication: [`docs/publishing.md`](docs/publishing.md).
- `callisto.toml` keys: [`docs/config.md`](docs/config.md).
- Diagnostic codes: [`docs/errors.md`](docs/errors.md).
- Behavior, including `callisto matrix`: [`docs/specs/`](docs/specs/INDEX.md).
