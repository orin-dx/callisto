# callisto-cli

## 0.26.0

_2027-01-02 · [compare](https://github.com/orin-dx/callisto/compare/callisto@0.25.1...callisto@0.26.0)_

### Minor Changes

- **Two JSON keys are renamed before 1.0.** Each now says what it holds. ([#789](https://github.com/orin-dx/callisto/pull/789))

  **Breaking:** `callisto --format json release pending` lists unfinished releases under `commits` (was `pending`), and each entry of `lockfileRefreshResults` in `callisto --format json version` names the lockfile as `path` (was `filename`). Update any script that reads the old keys. The `pending` count in `status` is unchanged.

  **Action:** When you move a generated release workflow to this version, regenerate it or change `.pending[0].source` to `.commits[0].source` in the same commit that changes the pinned Callisto version. A workflow left with the old query finds nothing to release and does not fail.
- **JSON diagnostics say `errorUnderStrict` instead of `escalatedBy`.** A script can now tell which warnings `--strict` turns into errors without reading the key as proof that `--strict` was passed. ([#790](https://github.com/orin-dx/callisto/pull/790))

  **Breaking:** diagnostics in `--format json` output carried `"escalatedBy": "strict"`, with or without `--strict`. They now carry `"errorUnderStrict": true`, omitted when false. Replace reads of `escalatedBy` with `errorUnderStrict`.
- **Fewer error codes.** Errors that mean the same thing and have the same fix now share one code, so there is less to look up or match on. ([#785](https://github.com/orin-dx/callisto/pull/785))

  **Breaking:** these error codes are retired; match the new code instead: E315 -> E266, E212 -> E114, E054 -> E052, E209 -> E012, E310 -> E010, E109 -> E249, E274 -> E214, E276 -> E309, E236 and E237 -> E238, E285-E294 and E296 -> E297, E221 -> E137, E215 -> E295, E219 -> E308, E161 and E177 -> E171.
- **`callisto matrix` output is smaller.** It now lists only what a build workflow uses to plan its jobs. ([#786](https://github.com/orin-dx/callisto/pull/786))

  **Breaking:** `callisto matrix` no longer prints `runtimeVersions`, `platformTargets.*.source`, or the `platform`, `arch` and `abi` of each target. It also no longer reads `engines.node` or `requires-python`, so a wrong type there no longer fails the command. Scripts that read these keys should use `kind` for the declaring field, `triple` for the platform, and read runtime ranges from `package.json` or `pyproject.toml`. Generated workflows need no change.
- **Command output is easier to read.** Reports align in columns, with colour for package names, new versions, bump size and warnings. ([#791](https://github.com/orin-dx/callisto/pull/791))

  - The version plan says why each package bumps: its changesets, its group, or the dependency that moved.
  - Colour follows `NO_COLOR`, `FORCE_COLOR` and whether output is a terminal; layout is the same either way.
  - `callisto init` ends with numbered next steps.

  **Scripting:** text output is for people and its wording changed (boxed tables are gone, `[warning]` is now `warning:`). Use `--format json` in scripts.
- **Commands and flags are tidied before 1.0.** Several options did nothing or duplicated another, and now either work or are gone. ([#787](https://github.com/orin-dx/callisto/pull/787))

  **Breaking:** `callisto status --strict` and `--since` now exit 1 when they report an error, without `--check`. Drop them from a job that must not fail.

  **Breaking:** `version --diff --format json` is a usage error; the flag printed nothing there.

  **Breaking:** `version --allow-empty-changesets`, `release inspect` and `help` are removed. Set `[validation] allow-empty-changesets = true`, read the JSON file directly, and use `--help`.

  **Breaking:** `schema --type release-receipt` is now `schema --type release`, and `--type changeset` is removed. `release-pr verify` no longer prints `ok`: its exit status says whether the decision verified.
- **`init --product-package` takes an `ecosystem/name` id.** It now names packages the same way every other package argument does. ([#790](https://github.com/orin-dx/callisto/pull/790))

  **Breaking:** `init --product-package` accepted a bare name such as `tool`. It now fails with `E317` (`E316` for `cargo:tool`) and exits 2. Write `cargo/tool`. The interactive product question still takes a row number or a bare name only one package has.
- **The migration hints for two old config keys are gone.** `[[package-set]]` and `[release] forge-repository` are now reported as unknown keys (E325) like any other. ([#788](https://github.com/orin-dx/callisto/pull/788))

  **Action:** if you upgrade from before they moved, rename `[[package-set]]` to `[[package]]`, and `forge-repository` to `[changelog] repository`.

### Patch Changes

- **JSON output is one line when a program reads it.** `--format json` is indented only on a terminal, so scripts and agents read about a quarter to a third less for the same data. ([#792](https://github.com/orin-dx/callisto/pull/792))
- **Errors are short and copyable.** Each prints as `error[CODE]: message` with its help on the next line, never hard-wrapped, so a suggested command pastes whole. ([#793](https://github.com/orin-dx/callisto/pull/793))

  **Scripting:** the boxed error layout is gone. Use `--format json` to read errors in scripts.
- **`callisto schema` now describes what commands print.** The `status`, `version`, `snapshot`, `init` and `matrix` schemas include the `command` and `dryRun` keys their JSON output carries. ([#783](https://github.com/orin-dx/callisto/pull/783))
- **Clearer errors for an empty repository and unknown package names.** Each now says what is wrong and what to do next. ([#794](https://github.com/orin-dx/callisto/pull/794))

  - `release` and `release --dry-run` in a repository with no commits tell you to commit first instead of showing a failed git command.
  - An unknown package name with no close match lists the packages in your workspace.
  - `version` no longer says there are no pending changesets when it skipped one that names an unknown package.
- **`callisto init` gives commands you can paste.** Its next steps list `gh secret set` for each secret, link your repository's Actions settings, and say which tokens to leave unset with trusted publishing. ([#794](https://github.com/orin-dx/callisto/pull/794))
- **Commands start faster in large repositories.** Finding packages now lists directories on several threads and no longer checks each file twice; on a generated repository of 220,000 files that step fell from 1.1s to 0.16s on macOS. ([#778](https://github.com/orin-dx/callisto/pull/778))
- Dependency updates
  - `callisto-graph` → `0.26.0`
  - `callisto-manifests` → `0.26.0`
  - `callisto-model` → `0.26.0`

## 0.25.1

_2027-01-01 · [compare](https://github.com/orin-dx/callisto/compare/callisto@0.25.0...callisto@0.25.1)_

### Patch Changes

- **npm reads and lockfile refreshes no longer see the job's OIDC token.** Only the publish command receives `ACTIONS_ID_TOKEN_REQUEST_TOKEN` and `ACTIONS_ID_TOKEN_REQUEST_URL`, so trusted publishing and provenance work as before. npm tokens and config still reach every npm command that needs them. ([#769](https://github.com/orin-dx/callisto/pull/769))
- **The validate and release actions no longer fail on a fresh runner that lacks your Rust toolchain.** Parallel `cargo` calls could each try to install it and fail with `the 'cargo' binary ... is not applicable`; the actions now install it once first. ([#773](https://github.com/orin-dx/callisto/pull/773))
- **`callisto version` no longer hangs on a stuck lockfile refresh.** A package manager that never returns is stopped after 15 minutes with E025; changesets stay on disk, so rerun `callisto version` once it is fixed. ([#770](https://github.com/orin-dx/callisto/pull/770))
- **Output from registries and package managers can no longer control your terminal or CI log.** Callisto strips terminal control sequences (colours are kept) and breaks `::command::` and `##[command]` lines in the tool output it shows. ([#775](https://github.com/orin-dx/callisto/pull/775))
- **A repository's Cargo config can no longer run a program against your registry token.** When Callisto hands `cargo` a registry token, it also selects Cargo's built-in `cargo:token` provider for that registry, so a `credential-provider` in `.cargo/config.toml` is not run. To use another provider while a token is set, export `CARGO_REGISTRY_CREDENTIAL_PROVIDER` (or `CARGO_REGISTRIES_<NAME>_CREDENTIAL_PROVIDER`). ([#771](https://github.com/orin-dx/callisto/pull/771))
- **Parallel publishes on macOS no longer fail with a pipe error.** A registry command could fail with "a descendant process still holds its output pipes open" when another publish started at the same moment; Callisto now starts child processes one at a time, which closes the gap. ([#768](https://github.com/orin-dx/callisto/pull/768))
- **A release warns when a version it adopts is not the build it expected.** When a rerun finds an npm or crates.io version already published, Callisto compares its contents and prints a warning if they differ; the release still continues. ([#772](https://github.com/orin-dx/callisto/pull/772))

## 0.25.0

_2026-12-31 · [compare](https://github.com/orin-dx/callisto/compare/callisto@0.24.0...callisto@0.25.0)_

### Minor Changes

- **One `schemaVersion` on release stdout**: every `release` command now prints the shared report version on stdout, and `callisto schema` describes what they really print. ([#753](https://github.com/orin-dx/callisto/pull/753))

  - `callisto schema --type release-pending` prints the JSON Schema of `callisto --format json release pending`, the output release workflows read.
  - `callisto schema --type release-receipt` now describes the stdout of a `release` or `release execute` run that publishes, including `command` and `dryRun`, rather than the `--receipt` file.

  **Breaking:** `release plan`, `release execute`, `release artifact-manifest`, a publishing `release` and the `release --dry-run` intent output printed their file format's version as `schemaVersion` on stdout; they now print `schemaVersion: 1`. Files they write (`--out`, `--receipt`) are unchanged. A script that compared stdout `schemaVersion` to the file version should read the file, or expect 1. `callisto schema --type release-receipt` no longer validates the `--receipt` file: it requires the stdout keys `command` and `dryRun`.
- **PyPI publishing runs `uv publish`.** Releases upload Python distributions with uv instead of twine, and generated workflows install a pinned uv through a SHA-pinned `astral-sh/setup-uv`. ([#754](https://github.com/orin-dx/callisto/pull/754))

  - Each upload still names only the files the index lacks and never skips a file the server already holds; Callisto adopts a file only when the index shows the bytes it built.
  - Callisto hands the upload only `UV_PUBLISH_TOKEN`, or `UV_PUBLISH_USERNAME` and `UV_PUBLISH_PASSWORD`, plus the job's OIDC variables. The `PYPI_TOKEN` secret and action input are unchanged.

  **Breaking:** PyPI publishing ran `twine upload` and read `TWINE_USERNAME` and `TWINE_PASSWORD`; it now runs `uv publish` and ignores every `TWINE_*` variable. A local release now needs `uv` on `PATH`. Set `UV_PUBLISH_TOKEN` (or `UV_PUBLISH_USERNAME` and `UV_PUBLISH_PASSWORD`) where you set the twine variables; a token wins if both are set. uv does not read `~/.pypirc` or `REQUESTS_CA_BUNDLE`: for a private index with its own CA, set `SSL_CERT_FILE` (or `UV_SYSTEM_CERTS=1`).

  **Action:** Regenerate your release workflow if it publishes to PyPI: `callisto init --workflow --stdout` prints one that installs uv instead of twine.

### Patch Changes

- Dependency updates
  - `callisto-graph` → `0.25.0`
  - `callisto-manifests` → `0.25.0`
  - `callisto-model` → `0.25.0`

## 0.24.0

_2026-12-29 · [compare](https://github.com/orin-dx/callisto/compare/callisto@0.23.0...callisto@0.24.0)_

### Minor Changes

- **Changelog entries now link to the pull request that added each changeset.** Under the default `grouped` changelog layout, each changeset bullet appends its PR link directly to the headline so readers can jump straight to the change. ([#738](https://github.com/orin-dx/callisto/pull/738))

  - Links render as `([#N](https://github.com/<owner>/<repo>/pull/N))` when a GitHub repository is known (from `[changelog] repository` or `origin`), or `(#N)` when no repository is configured.
  - Multi-line summaries keep the link on the first line, leaving continuation bullets and `**Breaking:**` paragraphs untouched.
  - The `flat` changelog layout stays unchanged.
- **Preview planned file edits with `callisto version --dry-run --diff`.** Inspect the exact manifest, changelog, `pre.json`, and changeset changes before applying them, without writing anything to disk. ([#738](https://github.com/orin-dx/callisto/pull/738))

  - Run `callisto version --dry-run --diff` in text mode to print compact unified diffs (3 lines of context) for every file the plan edits, creates, or removes; ANSI colors follow `NO_COLOR` and TTY detection.
  - Lockfile refreshes are omitted from the preview because lockfiles are regenerated only when applying.
  - Passing `--diff` without `--dry-run` exits with status 2.
- **Generated release workflows build both macOS targets in one job on the Intel macOS runner.** macOS release builds use one job on GitHub's `macos-15-intel` pool, avoiding the arm64 queue cancellations and taking one slot of a plan's macOS job limit. ([#749](https://github.com/orin-dx/callisto/pull/749))

  - The `build` job builds a package's Apple targets in one macOS job; other targets keep one job each.
  - The `plan` job fails if the grouped jobs miss a target, repeat one, or reuse an artifact name.
  - `callisto matrix` now reports `hostRunner: "macos-15-intel"` for `aarch64-apple-darwin` and `x86_64-apple-darwin`, so update any script that matches `macos-latest`.

  **Action:** to pick up the new workflow, keep a copy of `.github/workflows/callisto-release.yml`, delete it, run `callisto init --workflow`, and re-apply your own changes from the copy.
- **Smoother Changesets v2/v3 migration in `init`, `pre enter`, and `callisto-validate`.** Workspaces migrating from Changesets carry over `linked` groups automatically, keep `pre.json` formatting when resuming, and can enforce changesets on pull requests through the validate action. ([#738](https://github.com/orin-dx/callisto/pull/738))

  - `callisto init` now translates `.changeset/config.json` `linked` groups into `[[linked-group]]` entries (`linked-<n>`) with the same glob expansion and hold-back warnings as `fixed`, strips a leading UTF-8 BOM on `.changeset/config.json`, holds back any `linked` group overlapping a `fixed` group, and drops both under `--versioning fixed` with clear warnings.
  - `.github/actions/callisto-validate` now accepts an optional `since` input (for example `since: origin/main`) to run `callisto status --check --since <ref>` and fail pull requests with uncovered package changes.
  - Resuming an exited `.changeset/pre.json` with `callisto pre enter <tag>` now preserves its UTF-8 BOM, line endings, indentation, and Changesets v3 minimal shape.
- **`[changelog] repository` sets where changelog links point.** Compare and pull request links can name a GitHub repository other than `origin` without affecting where releases go. ([#748](https://github.com/orin-dx/callisto/pull/748))

  **Breaking:** `[release] forge-repository` is removed. It looked like it chose the release destination, but releases always went to `origin`'s GitHub repository. A `callisto.toml` that still sets it now fails to load with E325. Move the value to `[changelog] repository` if your links should point elsewhere, or delete it.
- **Hand-written changesets now parse exactly as Changesets parses them.** The frontmatter is read as YAML, so notes written by hand or by other tools bump the same packages under callisto and `changeset version`. ([#711](https://github.com/orin-dx/callisto/pull/711))

  - Single-quoted names (`'@scope/pkg': minor`) are now applied; before, they named no package and the note was silently left unapplied.
  - Trailing comments, quoted change types (`pkg: "patch"`), flow mappings (`{ a: patch, b: minor }`), text before the opening `---` and an empty summary are now accepted instead of failing with E210.

  **Breaking:** Notes that Changesets itself refuses are now refused too. An unquoted name starting with `@` (`@scope/pkg: minor`) and a change type that is not lowercase (`pkg: Patch`) used to be accepted and now fail with E210. Quote the name (`"@scope/pkg": minor`) and write the change type in lowercase.
- **Packages that depend through `workspace:*`, `workspace:^` or `workspace:~` are released when the dependency leaves that range.** Plans now match Changesets and the range pnpm writes at publish. ([#712](https://github.com/orin-dx/callisto/pull/712))

  - The shorthand is read as the exact, caret or tilde range on the dependency's current version: a patch of a `workspace:*` dependency releases its dependents, a minor also releases `workspace:~` dependents, and a major releases all three.
  - The ranges are left as written; pnpm resolves them when it publishes.
  - Before, these dependents were never released by a dependency's bump, so their published manifests kept pointing at the old version.
- **Release plans no longer record a trust profile.** The field only ever held `gitCommit`, so the plan file is smaller and carries one less value to check. ([#715](https://github.com/orin-dx/callisto/pull/715))

  **Breaking:** `release execute` and `release artifact-manifest` refuse a plan written by an earlier Callisto with E215. Run `release plan` again with this version.
- **Fixed groups, linked groups and prerelease numbers now version exactly as Changesets does.** A repository moving from Changesets gets the same versions from `callisto version`. ([#713](https://github.com/orin-dx/callisto/pull/713))

  - A fixed group whose members are at different versions, tagged or not, releases every member at the highest member version bumped. It no longer stops with E106.
  - E106, E205 and E206 are retired: none of them can occur any more.
  - `callisto init` still does not translate a Changesets `linked` key: write a `[[linked-group]]` with the same members by hand.

  **Breaking:** In pre mode the prerelease number used to restart at 0 whenever the release part changed (1.0.1-next.0, then 1.1.0-next.0). It now runs on through the whole pre cycle, as in Changesets (1.0.1-next.0, then 1.1.0-next.1). A repository in the middle of a pre cycle continues from its current number on the next `callisto version` instead of restarting at 0. Nothing needs to be done unless a script expects the number to restart.

  **Breaking:** A linked group used to release every member whenever any member released. It now releases only the members that have changes, each at the group's highest version bumped by their highest severity; members with nothing to release keep their version, as in Changesets. Run `callisto version --dry-run` to see which members a release now includes.

### Patch Changes

- **Batch Git and preflight operations for large workspaces.** `status`, `version`, release previews, checkpoint resume, and `release-pr commit-plan` now run in a fixed number of Git processes regardless of package count. ([#734](https://github.com/orin-dx/callisto/pull/734))

  - Commit inference (`release-trigger = "auto"`) and release previews now batch multi-tag history and tree diffs instead of spawning one Git process per distinct tag commit.
  - Preflight checks run once per `version` apply, deduplicate write probes by directory, and query ignored paths in one `git check-ignore` process.
  - `release-pr commit-plan` and checkpoint resume now batch `git hash-object` and index checks, and clean-tree partial-run checks skip reading historical manifests.
- **Callisto is now MIT licensed.** Every crate, including the `callisto` CLI, moves from FSL-1.1-MIT to MIT from this release, so you can use, fork and redistribute it under the same terms as Changesets or Knope. ([#747](https://github.com/orin-dx/callisto/pull/747))
- **One error code for an invalid release run envelope:** `callisto release` and `callisto release execute` now both report E178 when the orchestration revision or artifact manifest does not match the intent; E234 is retired. ([#729](https://github.com/orin-dx/callisto/pull/729))
- **Package names with an unsupported ecosystem prefix are rejected as unqualified.** `go/foo`, `maven/foo` and similar now fail with E317 wherever `callisto.toml`, `add --package` or `matrix --package` needs an `<ecosystem>/<name>`, instead of a later "package not found" (E102). ([#715](https://github.com/orin-dx/callisto/pull/715))

  - Only `cargo/`, `npm/` and `pypi/` are ecosystem prefixes.
- **Reject invalid package names during workspace discovery.** Workspace manifests declaring empty, flag-like (leading hyphen), leading-slash, or path-traversal package names now fail loudly with E209 instead of falling back to an unvalidated bare package ID, while valid PEP 503 PyPI names containing consecutive dots (`My..Lib`) parse and round-trip cleanly. ([#727](https://github.com/orin-dx/callisto/pull/727))
- **Harden release safety checks, changelog extraction, and npm packing.** Releases now catch stale dual-manifest versions, read BOM-prefixed npm tarballs, and extract release notes accurately. ([#733](https://github.com/orin-dx/callisto/pull/733))

  - Dual-manifest packages now check every selected ecosystem against the published-version guard (`E320`) instead of only the primary ecosystem.
  - Changelog section lookup ignores `##` headings inside fenced code blocks, handles UTF-8 BOM headers, and stops at adjacent headings without leaking older release notes.
  - `release pack-npm` now reads UTF-8 BOM-prefixed `package.json` manifests inside packed tarballs instead of failing with `E306`.
- **Faster release previews and safer lockfile refreshes.** `callisto version`, `release pending` and local releases do less repeated work, and lockfile refreshes no longer run install scripts. ([#744](https://github.com/orin-dx/callisto/pull/744))

  - A Cargo root that is both a package and a workspace is now rewritten in one write, so an interrupted `version` cannot leave it half-updated.
  - `release pending` and partial-run checks read the files they need in batches instead of once per package.
  - `callisto version` runs `pnpm` and `bun` lockfile refreshes with `--ignore-scripts`.
- **Fix dependency range rewriting and linked-group peer escalation.** Upper-bound specs, short Cargo bounds, inline-table Cargo workspaces, and linked-group peer escalations in prerelease mode now behave consistently. ([#732](https://github.com/orin-dx/callisto/pull/732))

  - Upper-bound-only `<`, `<=`, and `>` Cargo and npm ranges are no longer narrowed during floor raises or silently lifted past their cap; out-of-range targets now report `E319`.
  - Compound Cargo ranges with 1- or 2-component upper bounds such as `>=1.0.0, <2.0` or `>=1.0, <2` now rewrite cleanly instead of failing.
  - Inline-table `workspace = { ... }` and `workspace.package` tables in root `Cargo.toml` files now update without error.
  - Linked and fixed groups in prerelease or pre-exit mode now propagate escalated severities to peer dependents even when a member's target version does not change.
- **Crate packaging no longer exposes Cargo registry tokens to build scripts:** `callisto release package-cargo` fetches dependencies with your registry tokens, then packages offline with every `CARGO_REGISTRY_TOKEN` and `CARGO_REGISTRIES_<NAME>_TOKEN` withheld, so build scripts and proc macros cannot read them. ([#719](https://github.com/orin-dx/callisto/pull/719))

  - Crates that depend on a private registry requiring authentication still package: the fetch step uses the token.
- **Detect nested npm, pnpm, and Bun workspaces for `workspace:` dependencies.** Monorepos with a JavaScript workspace nested under a Cargo or Python root, or rooted by `bun.lock` / `bun.lockb`, now resolve and rewrite `workspace:` ranges instead of treating them as opaque strings. ([#732](https://github.com/orin-dx/callisto/pull/732))
- **Fixed GitHub Actions setup and Cargo-only workflow permissions:** `callisto-validate` now works from external repositories with clean Markdown step summaries and matching problem-matcher annotations, `setup-callisto` registers the problem matcher from its own action path without exposing `GH_TOKEN` to local source builds, and Cargo-only workflows generated by `callisto init` no longer request `id-token: write`. ([#720](https://github.com/orin-dx/callisto/pull/720))
- **Report complete diagnostics in `status`, `snapshot`, and release previews.** Commands no longer hide or abort on recoverable diagnostics. ([#733](https://github.com/orin-dx/callisto/pull/733))

  - `callisto status` now reports an `UnknownPackage` diagnostic instead of aborting with `E102` when a v3 prerelease exit archive references a removed package.
  - `callisto snapshot` now surfaces dependency-rewrite diagnostics (such as `catalog:` warnings) in its text and JSON output.
  - Release previews no longer hide changed but unreleased siblings in a linked group when another member of the group releases.
- **Linked-group prereleases and credential redaction fixes.** Releases in pre mode, PR links in changelogs, and command output that may carry tokens now behave correctly. ([#743](https://github.com/orin-dx/callisto/pull/743))

  - Members of a `linked` group in pre mode now share one prerelease counter, so `version --emit-decision` no longer fails with a divergent group target.
  - Changelog PR links count only changeset files directly in the changesets folder; `README.md` and files in subfolders are ignored.
  - Python versions are written to the table that already holds `version` (`[project]`, Poetry or Flit).
  - Child tools no longer inherit npm credential variables (`npm_config_*` tokens and passwords) unless they are npm tools that need them, and quoted `_authToken` values, `Basic` credentials and multi-line secrets are redacted from output.
  - Git output that hit the capture limit is refused instead of being parsed as complete.
  - A command that never reads its input no longer hangs `callisto` after it exits.
  - PyPI upload files that are symlinks are refused.
- **Fixed legacy Flit publishability, PEP 621 dynamic-version safety, and symlinked manifest discovery:** Legacy `[tool.flit.metadata]` packages are now recognized as publishable to PyPI, `write_version` refuses to inject a static `[project].version` alongside `dynamic = ["version"]`, and workspace discovery rejects symlinked canonical manifest files at read time. ([#723](https://github.com/orin-dx/callisto/pull/723))
- **Callisto releases now carry `vX.Y.Z` tags, so Dependabot can update pinned Callisto actions.** Dependabot could not read `callisto@X.Y.Z` as a version and moved pins to an unreleased commit; generated workflows now write `# vX.Y.Z` after each pinned commit, and every release from this one on has an immutable `vX.Y.Z` tag on its release commit. ([#750](https://github.com/orin-dx/callisto/pull/750))

  - `setup-callisto` steps no longer pass `version:`: the action installs the release its pinned commit belongs to, so a Dependabot bump moves every step to the new release together.

  **Action:** in a workflow you already generated, change each `# callisto@X.Y.Z` comment after a Callisto action pin to `# vX.Y.Z` and delete the `with: {version: callisto@X.Y.Z}` lines under `setup-callisto`, or regenerate the workflow (`callisto init --workflow --stdout` prints it).
- **Honored Cargo `publish = ["<registry>"]` arrays:** Callisto now reads named registries from `[package] publish` (including `publish.workspace = true`) instead of treating every publishable crate as `crates-io`, routing `cargo info` and `cargo publish` to the declared registry once configured under `[registries]` and failing with `E330` when unconfigured. ([#721](https://github.com/orin-dx/callisto/pull/721))
- **Generated release workflows keep credentials away from setup tools.** Workflows from `callisto init --workflow` and the `callisto-action` now install tools before any credentialed checkout and skip steps a release does not need. ([#741](https://github.com/orin-dx/callisto/pull/741))

  - `callisto-action` installs the prebuilt Callisto binary only: it no longer sets up Rust or restores and saves a shared Cargo cache.
  - The `execute` job installs Callisto and `twine` before the checkout that keeps Git credentials, and installs `twine` only when the release publishes a Python package.
  - The release PR job now sets up `uv`, Poetry or PDM when a Python workspace keeps that lockfile, so `callisto version` can refresh it.
  - The matrix workflow downloads binaries, Python and npm artifacts into separate folders and fails on a file name collision instead of overwriting.
  - `callisto init --artifact-target` refuses a target triple Callisto cannot schedule.

  **Action:** to pick up the new workflow, keep a copy of `.github/workflows/callisto-release.yml`, delete it, run `callisto init --workflow`, and re-apply your own changes from the copy.
- **Clearer `--strict`, a printable release workflow and a version hint on unknown config keys.** ([#751](https://github.com/orin-dx/callisto/pull/751))

  - **`--strict` fails on release-breaking warnings:** its help now says it escalates only the warnings that would break a release (those with `escalatedBy` in JSON), not every warning. A napi platform package missing from its owner's `optionalDependencies`, which would publish as a package of its own, is now one of them.
  - **`callisto init --workflow --stdout`:** prints the generated release workflow instead of writing it, even when the file exists, so you can diff yours against the current template: `callisto init --workflow --stdout | diff .github/workflows/callisto-release.yml -`.
  - **Unknown config keys (E325) name your Callisto version:** a key added in a newer release needs that release, so the help now says which version you are running.
- Dependency updates
  - `callisto-graph` → `0.24.0`
  - `callisto-manifests` → `0.24.0`
  - `callisto-model` → `0.24.0`

## 0.23.0

_2026-12-16 · [compare](https://github.com/orin-dx/callisto/compare/callisto@0.22.0...callisto@0.23.0)_

### Minor Changes

- **A local-path or `file://` `origin` previews like no `origin`.** `init` and `release --dry-run` work in such a repository, and a real release explains which `origin` it needs.

  - `release --dry-run` shows the plan with one note saying why tags are not bound.
  - `init` sets up the workspace and notes once that `origin` is not hosted.
  - `callisto release` refuses it and names the accepted forms: an `https://` or `ssh://git@` URL, or `git@host:owner/repo`.
  - The error never prints the URL; run `git remote get-url --push origin` to see it.
- **`setup-callisto` and `callisto-action` no longer install moon.** Jobs that only run Callisto skip the moon and proto download.

  **Breaking:** Both actions used to install moon 2.6.3 and the `.prototools` toolchain through `moonrepo/setup-toolchain`. They now install only Rust and Callisto.

  **Action:** If a job runs moon after either action, add `uses: moonrepo/setup-toolchain@<sha>` to that job before the moon step.
- **`setup-callisto` always verifies the Callisto release it installs.** The job that holds your publish credentials only runs a binary the Callisto release workflow attested.

  **Breaking:** `setup-callisto` no longer accepts the `verification` input and never falls back to crates.io. It downloads the release archive and runs `gh attestation verify` before extracting it; a missing platform asset, a failed verification or a missing `gh` fails the step.

  **Action:** Remove `verification:` from your workflow. On runners without `gh`, or on other CI systems, follow `docs/install-in-ci.md`.

  - GitHub-hosted runners include `gh`, so most workflows need no other change.
  - The `version` input takes `latest`, a version such as `0.21.0`, or a tag such as `callisto@0.21.0`.
  - Releases made before the first attested release cannot be installed by the action.
- **Callisto reads only the release files it writes.** A release never runs from a decision file this version could misread: you get a clear error instead.

  **Breaking:** Release decision files (`.callisto/release-decision.json`) written by older Callisto versions were still read, by `release plan`, `release pending` and inside release intents. They are now refused with E166, naming the version found. `release pending` still recognizes a release an older version finished, so it keeps finding newer unfinished releases.

  **Action:** Before upgrading, finish any merged release with the Callisto version that made it. After upgrading, re-run the release-PR workflow so an open release PR is written again with a new decision.
- **`release --dry-run` tells you to run `callisto version` first.** A preview that shows less than you expect now names the next step.

  - It appears while changesets are waiting to be versioned for the packages being released, and when `release` has nothing to release yet.
  - With `--package`, only the selected packages and their groups count.
  - It does not appear in a prerelease cycle, where `callisto version` is already the next step.
- **`callisto add` starts from what you changed.** Packages changed since their last release are listed first and marked `*`, so a typical changeset is Enter, pick bumps, type a summary.

  **Choosing packages**

  - Pick by number, range (`1-3`) or package name on one line; Enter keeps the marked ones.
  - An exact package name wins over a row number.
  - When a listed name cannot be typed, such as one with a space, the list asks for row numbers.
  - `init` asks for the product package the same way, and accepts any name `--product-package` accepts.

  **Writing the summary**

  - A review shows each bump and the summary before anything is written.
  - Leave the summary empty to write a longer one in `$VISUAL` or `$EDITOR`.

  **Cancelling**

  - Esc or Ctrl-C at any `add` or `init` question prints `Cancelled, nothing written.` and exits 130.

  **Breaking:** `add` and `init` prompt only when stdin and stderr are terminals and the format is text. Before, a terminal on stdin was enough, so `callisto add 2>log` or `callisto --format json add` opened the wizard; now `add` exits 2 with E214 and `init` with E240. In scripts, pass `--package` and `--summary` to `add`, and `--yes` to `init`.
- **`init` output is shorter.** It summarizes the workflow it writes in one line instead of printing the file, and shows each note once.

  - The summary names the workflow file, the branch it runs on and what it does.
  - In an interactive run, the notes come before the write question.
  - With `--format json`, the report lists the notes too.
  - `init --workflow` in a configured workspace says it wrote the workflow, not that it initialized the configuration.

### Patch Changes

- **Python version ranges keep their precision when a bound has a suffix.** A dependent requirement with a post, dev or pre-release bound is rewritten at the precision it was written with.

  - `>=1.2.3.post1,<1.3` becomes `>=1.2.4,<1.3` instead of widening to `<2`.
  - `~=1.2.post1` becomes `~=1.2` instead of narrowing to `~=1.2.1`.
- **`setup-callisto` no longer installs Rust when it downloads Callisto.** Release jobs that only need the binary start faster, and the publishing job no longer restores a Cargo cache that a build job saved.

  - A Rust toolchain and the shared Cargo cache are set up only for `source: local`, which builds Callisto from source.
- **An explicit `[cascade] bump-severity = "patch"` is no longer labeled `(default)`.** `version` explanations now show the setting as configured in `callisto.toml`.
- **Release tags reach exactly the repositories `git push origin` would.** Callisto pushes, checks and confirms each release tag at every `origin` push URL, as Git resolves it.

  - A tag counts as released only when every push URL holds it; a push URL that cannot be read leaves the release unfinished.
  - The push carries only the release tag: `push.followTags`, a mirror `origin` and `submodule.recurse` add nothing.
  - Push URLs naming different GitHub repositories, or containing whitespace or control characters, are refused with E132 before anything happens.
- **Changesets 3.1 notes with `_` metadata are read.** A note that carries the reserved `_:` metadata mapping now bumps its packages instead of failing to parse; the metadata is kept when the note is archived but is not used in changelogs.
- **A release asset whose file changed after verification is no longer uploaded.** The executing job re-hashes each GitHub release asset just before `gh release upload` and stops with the byte-mismatch error, instead of attaching the wrong bytes to the draft release and failing afterwards.
- **Faster commit inference for many auto packages.** `version` and `status` now read history once for all `release-trigger = "auto"` packages that share a last release, instead of once per package.
- **An archived changeset naming a removed package exits 1, not 2.** Scripts can tell a workspace file to fix from a mistyped `--package`, which still exits 2; the JSON error now carries the changeset's `path`.
- **`callisto init` always ends with its next steps.** They print even when no workflow was written, and point at `callisto version --dry-run` to preview the bumps.

  - With a workflow, they say to turn on "Allow GitHub Actions to create and approve pull requests" (Settings, Actions, General); the release PR job also names that setting when GitHub refuses the PR.
  - The `callisto add` wizard's next step points at `callisto version --dry-run`.
- **Files whose path starts with a colon are no longer refused as ignored.** A plan writing `:core/Cargo.toml` is refused only when Git really ignores that file, not because `.gitignore` lists `core/`.
- **A crates.io-only release no longer fails with a false dependency cycle (E104).** A package with both a `Cargo.toml` and a `package.json` releases its crates even when its npm manifests depend on each other.

  - A cycle among packages the release actually publishes still fails with E104.
- **`release pending` judges each release by its own config.** Adding `github-release`, publishing a package that was `publish-to = ["none"]`, or changing a tag template no longer reopens releases that already finished, and removing a target no longer hides a GitHub release an older release still owes.
- **A prerelease baseline stays with the package that recorded it after the package gains a manifest in another ecosystem.** `version` no longer drops the baseline or fails with E245 when unrelated packages share its old name.
- **`callisto release pending` now checks GitHub releases without a `[release]` table.** A package with `github-release` in `publish-to` whose tag exists but whose GitHub release is missing, a draft or unreadable is listed as unfinished, so the release workflow reruns it instead of treating it as done.
- **The release-PR action no longer deletes a `body.json` in your working directory.** It writes its GitHub request to a temporary file, so your file with that name is left untouched.
- **The generated release workflow reliably detects a release commit.** Its check no longer depends on a `grep` pipeline that can fail spuriously under `pipefail`, and it still finds the decision file when the job runs from a subdirectory. To pick it up, delete `.github/workflows/callisto-release.yml` and run `callisto init --workflow`.
- **Release PRs and changelogs name the dependency version actually released.** A dependent bumped by a dependency's change reports that dependency's final version, including after a fixed group realigns it.
- **Poetry constraints at the numeric limit no longer crash Callisto.** A caret, tilde or wildcard constraint whose upper bound would pass 18446744073709551615 is now kept as written and shown as an unsupported constraint instead of aborting `status` and `version`.
- **A failed `callisto init` can be run again.** If `init` cannot write `.changeset/README.md`, it stops before writing `callisto.toml`, so rerunning it once the directory is writable finishes the setup.
- **Python builds no longer dirty the checkout.** A setuptools package's `build/` and `*.egg-info` no longer fail the next release step with E267.

  - The sdist and wheel are built in a temporary copy of the committed tree, with your `.gitattributes` filters such as Git LFS applied.
  - A build cannot read untracked or ignored files, or the Git history.
- **Python versions with a post segment and a pre-release or dev segment are now prereleases.** Versions such as `1.2.3.post1.dev1` and `1.2.3rc1.post1` are finalized by `callisto pre exit` and marked as prereleases on GitHub releases, and finalizing never moves a version backwards.
- **`version` and `release` read renamed changesets and files correctly, and your Git config no longer changes which history they read.** A renamed changeset now keeps the pull request that renamed it, and settings such as `log.follow`, `log.diffMerges=off`, `log.showRoot=false` and `diff.renames` no longer hide a merge's files, a file added in the first commit or a staged manifest removal.
- **A failed tool's own error now reaches you.** When pnpm, twine, git or another tool fails, the error shows its exit status as a plain number (`exited with status 1`, or `was killed by a signal`) and the end of what the tool printed on stderr and stdout, so pnpm's message on stdout is no longer lost. Credentials stay redacted.
- **Commands return sooner.** `status`, `version` and `release --dry-run` take about half as long, and the release PR body of a large workspace builds several times faster.
- **`release --dry-run` says when it could not check a package name.** When the registry cannot be reached, the preview still shows the plan and adds a note naming each first release whose name it could not check, instead of looking as if the name were free.
- **`pre enter` and `pre exit` stage only their own `pre.json`.** A changesets directory named with glob characters, such as `notes*`, no longer also stages a neighbouring `notes-other/pre.json`.
- **A release is no longer refused over a dependency in a manifest it does not publish.** Releasing only a crate proceeds even when the same package's npm manifest depends on something you have not released.

  - A dependency is required only when the dependent's own manifest declares it and the dependency publishes to that registry.
- **Callisto's git commands behave the same on every machine.** Git never waits on a credential prompt, and your git settings and language no longer change what Callisto reads.

  - A missing credential fails the command instead of hanging.
  - Colour and path settings such as `color.grep` and `grep.fullName` no longer hide which package owned an older tag.
  - An `origin` push URL containing a line break is refused with E132 before anything happens.
- **Generated release workflows publish a release commit wherever it lands in a push.** A merged release PR followed by another commit in the same push, as a merge queue can batch it, now publishes instead of being skipped for good.

  - The workflow asks `callisto release pending` for the oldest merged release that did not finish, so a release that failed or was skipped is picked up again on the next push.
  - Workflow runs now go one at a time, so two runs never publish the same release.
  - A pending release holds back the next release PR until it finishes. To abandon one that cannot finish, revert its release payload, including `.callisto/release-decision.json`: `callisto release pending` no longer lists releases older than that revert.

  **Action:** regenerate your release workflow to get this: delete `.github/workflows/callisto-release.yml` and run `callisto init --workflow`.
- **`callisto status | head` and other early-closing pipes no longer fail.** A closed stdout ends the output quietly, and a closed stderr no longer changes how a command exits.

  - This holds for every command, `help`, `--help` and `--version` included, in text and JSON.
  - A command still fails when it cannot show something you must answer or confirm, such as `add`'s questions or `init`'s review, or cannot write a file such as a changeset.
- **Package names with whitespace at either end are no longer lost from changesets.** `callisto add` quotes such names, so `status` reads the change back.

  - A package name with a line break fails with E268 before anything is written.
- **Faster `status`, `version` and `release` on large workspaces whose packages moved or share names.** Working out which package owned a `pre.json` baseline or a tag now starts the same few git processes however many packages the workspace has.

  - Before, each package that had moved since its tag or since the prerelease began, and each `pre.json` key in another ecosystem's name, cost several git processes.
- **The generated workflow releases pnpm, yarn and Bun workspaces.** The jobs that pack npm packages and refresh lockfiles now install the workspace's package manager, and the pack job installs dependencies from the lockfile first, so `workspace:` ranges resolve in a fresh CI checkout.

  - pnpm and Bun use the version `packageManager` or `devEngines.packageManager` pins, else a pinned default; yarn comes from Corepack.

  **Action:** If you release a pnpm, yarn or Bun workspace with the generated workflow, delete `.github/workflows/callisto-release.yml` and run `callisto init --workflow` to regenerate it.
- **Tag templates are read as literal text.** A `tag-template` or `previous-tag-templates` entry such as `api{v2}@{version}` now reads the tags it made as the last release instead of missing them and proposing a spurious bump.

  - A template may contain `]`, which Git allows in tag names; it no longer fails with E262.
- **The release PR shows each change exactly as the changelog will.** What's Changing lists every entry as it will appear in `CHANGELOG.md`, grouped under collapsible Major, Minor and Patch blocks.

  - Triggered by names the changesets behind each bump, or counts them when there are more than three.
- **The release PR no longer invites edits to its branch.** Its workflow instructions said you could edit the release branch by hand, but each push to the base branch rebuilds it and overwrites those edits; they now say so, and point you at the changesets instead.
- **`callisto version` refreshes `poetry.lock` with Poetry 2.** It now runs `poetry lock`, which keeps your locked dependency versions, instead of the `--no-update` flag Poetry 2 removed, so the version run no longer fails with E208 after bumping manifests.

  **Action:** Upgrade to Poetry 2 or later if a `poetry.lock` is refreshed. With Poetry 1, `callisto version` stops with E021 before changing any file, because Poetry 1's `poetry lock` would update locked dependencies. Pass `--no-refresh-lockfiles` to skip the refresh instead.
- **Release checks run before merge, not only at `callisto release`.** A crate missing what crates.io requires, or a `product-package` that is not in the workspace, now fails where you can still fix it.

  - The release PR body, `release plan` in CI and the `init` preview stop with E323 for a first crates.io release with no `description` or `license`, naming every missing field.
  - `status --check`, `version` and every other command fail with E197 when `[release] product-package` names no package in the workspace.
  - `init` writes the config even when the release it previews would fail, and reports the error as a `release-blocked` warning, in `--format json` too.
  - `release plan --package` on a package with no publish target now says so (E169), as `release --package` does.
- Dependency updates
  - `callisto-graph` → `0.23.0`
  - `callisto-manifests` → `0.23.0`
  - `callisto-model` → `0.23.0`

## 0.22.0

_2026-11-21 · [compare](https://github.com/orin-dx/callisto/compare/callisto@0.21.1...callisto@0.22.0)_

### Minor Changes

- **Shorter release configuration.** List your build targets once and let Callisto name each asset, and drop `forge-repository`.

  - **How to adopt:** replace repeated `[[release.artifact]]` blocks for the product with `targets = [...]` and `asset-name = "tool-{target}.tar.gz"` under `[release]`. Keep `[[release.artifact]]` for another package's artifact or an irregular name such as a Windows `.zip`.
  - `forge-repository` is optional: Callisto uses the `origin` GitHub repository, which every release already required it to equal.
  - `callisto init` now writes `targets` and one `asset-name` template, named after the single binary or after the package when it has several.
  - **Limits:** `{target}` is the only placeholder. A target named by both `targets` and a `[[release.artifact]]` of the product is E197.

  **Breaking:** `callisto init` no longer asks for or accepts `--forge-repository`.

  **Action:** drop `--forge-repository` from scripted `init` calls.
- **Generated release workflows publish only what a credential-free job built.** Package scripts, build backends and crate builds no longer run in the job that holds your registry tokens.

  - The publish job uploads exactly the Python files and npm tarballs that a job without credentials built and sealed.
  - Crates publish with `cargo publish --no-verify` after a credential-free job compiled every crate of the release, including a Cargo workspace under a directory such as `native/` with no root manifest.
  - The simple workflow now has `version-pr`, `package` and `execute` jobs.
  - The build-matrix workflow gains `attest`, `package-cargo` and `pack-npm` jobs.
  - Only `execute` holds secrets, and only the attestation job holds an OIDC token without checking out your code.
  - npm packages are packed by their workspace's own package manager, so `workspace:` and `catalog:` ranges are rewritten in the published tarball.
  - A local `callisto release` still verifies crates and packs in place, with registry credentials withheld from the build.

  **Breaking:** npm publishes ran the `prepublishOnly`, `publish` and `postpublish` hooks. They now run `npm publish <tarball> --ignore-scripts`, so those hooks no longer run, and `prepack` and `prepare` run in the pack job, which has no registry credentials. Move work that must run at publish time into `prepack` or a step of your own after `execute`.

  **Breaking:** the simple workflow published whenever an untagged version was merged. It now publishes only when a push adds or changes the release decision file. Release through a push that adds or changes that file.

  **Breaking:** an npm or PyPI publish that is not sealed in the artifact manifest used to proceed. It now fails with E306 before anything is published. Regenerate the workflow so the credential-free job seals it.

  **Breaking:** `npm publish <tarball>` does not read a registry set in `.yarnrc.yml` or `bunfig.toml`, and Yarn and Bun token settings are not used either. A yarn workspace whose `.yarnrc.yml` sets `npmPublishRegistry` or `npmRegistryServer` (at the top level or under `npmScopes`), or a bun workspace whose `bunfig.toml` sets a registry, now fails with E168 before anything is published. Move the registry to `publishConfig.registry` in your package's `package.json`, or to `.npmrc`, and keep the publish token in `NPM_TOKEN`.

  **Action:** delete `.github/workflows/callisto-release.yml`, regenerate it with `callisto init --workflow`, and close any stray release PR it opened. Yarn and Bun users: move the registry to `publishConfig.registry` or `.npmrc`. Move work from `prepublishOnly`, `publish` or `postpublish` into `prepack` or a step after `execute`.
- **Changesets 3.x prerelease cycles work.** A repository mid-cycle with the `pre.json` that `@changesets/cli` 3.x writes (only `mode` and `tag`) now versions, reruns and exits instead of failing with E114.

  - Applied changesets move to `.changeset/pre/`, as Changesets v3 does, and are released together at `pre exit`.
  - `pre.json` is written back in the shape it was read, v2 or v3, and keeps keys Callisto does not know. A cycle Callisto starts with `pre enter` still writes v2.
  - The E114, E115 and E243 help no longer suggests deleting `pre.json` and re-entering, which would drop a cycle's archived notes.
- **`status --since <ref>` catches a pull request that forgot its changeset.** Run `callisto status --check --since origin/main` in CI to fail when a package changed on the branch and no changeset names it.

  - A package whose bump is inferred from commits passes without one.
  - A change that needs no release takes a changeset with severity `none`.
- **Dry-run refusals share one error code, and a no-op flag is gone.** `--dry-run` on a command that cannot preview now always fails with `E309`, naming the command.

  - Why it matters: one code to match instead of five, and fewer codes to keep stable.
  - How to adopt it: match `E309` where you matched `E216`, `E217`, `E218` or `E282`.
  - Limits: the message and fix text now name the command, for example `release plan refuses --dry-run`.

  **Breaking:** `callisto version --refresh-lockfiles` is removed. It did nothing, since lockfiles refresh by default. Remove the flag from scripts; use `--no-refresh-lockfiles` to skip the refresh.

  **Breaking:** `E216`, `E217`, `E218` and `E282` are retired and no longer emitted. `release artifact-manifest`, `release plan`, `release execute` and `release-pr commit-plan` with `--dry-run` now fail with `E309`, as `release build-python`, `release pack-npm` and `release package-cargo` already did.

  **Action:** update scripts that match `E216`, `E217`, `E218` or `E282` to match `E309`, and drop `--refresh-lockfiles` from `version` calls.
- **Release PRs open for releases inferred from commits.** A package with `release-trigger = "auto"` now gets a release PR from its commits alone; it no longer needs a changeset to be released.

  - `release-pr decide` opens a PR whenever `callisto version` would version a package, after groups and dependents.
  - A changeset that cannot be parsed now fails `release-pr decide` with the error `version` reports, instead of a green run that releases nothing.
  - `status` no longer warns `inferred-release-without-changeset`; that diagnostic code is gone.

  **Scripting:** `version --emit-decision` writes decision schema 3, which adds `consumedChangesets`. Release verification (E165) checks that the release commit deletes exactly those changesets. Schema 1 and 2 decisions still read.
- **`callisto init` migrates a Changesets config.**
  Switch an `@changesets/cli` 2.x or 3.x repository to Callisto without rewriting its groups or release branch by hand.

  - **Why it matters:** `init` reads `.changeset/config.json` and reports every setting it did not carry over, so none goes silently inert.
  - **How to adopt:** run `callisto init` in the repository.
    - Translated:
      - `fixed` becomes `[[fixed-group]]` entries, with globs expanded to the npm packages that exist now.
      - `baseBranch` becomes the branch filter of the generated release workflow.
    - Reported, not translated:
      - `linked`, `ignore` and `updateInternalDependencies`.
      - Any other non-empty key, such as `changelog` or `commit`.
  - **Limits:**
    - Add packages created after `init` to the fixed groups by hand.
    - A fixed group that uses negation (`!`), braces, character classes or extglobs is not written: the warning gives the block to paste once you have checked its members.
    - `linked` is not translated: a Callisto linked group bumps every member on each release, while Changesets bumps only members with changesets.

  **Action:** if `access` is `restricted` or absent and a scoped npm package has no `publishConfig.access`, `init` refuses (E342) unless you pass `--yes`, because Callisto publishes such packages as public. Set `publishConfig.access` in each listed package.json, or pass `--yes`.
- **Peer dependents now get a patch, not a major.** An out-of-range peer-dependency bump releases the dependent with `cascade.bump-severity` (patch by default), matching Changesets v3.

  **Breaking:** `cascade.peer-escalation` now defaults to `false`. Before, an out-of-range peer bump from a minor or major source released the dependent as a major. Now it gets `bump-severity`. To keep the old behavior, set `peer-escalation = true` under `[cascade]`, or add an explicit major changeset for the dependent.
- **Release pull requests run prerelease cycles.** After `callisto pre enter <tag>`, the release workflow keeps a release PR open: each new changeset, or new commit to a `release-trigger = "auto"` package, opens or updates it for the next prerelease, and after `callisto pre exit` it releases the stable versions.

  - `release-pr decide` no longer refuses pre mode, so E318 is retired.
  - A cycle with nothing new since its last prerelease needs no release PR.
  - Works with both Changesets v2 and v3 `pre.json` state.
- **Each registry has one name, used in both `[registries]` and `publish-to`.** You configure crates.io as `[registries.crates-io]`, the same name you publish to, and a mistyped registry kind is caught when the config loads instead of during a release.

  - **How to adopt:** `crates-io`, `npm` and `pypi` always exist. Add `[registries.crates-io]`, `[registries.npm]` or `[registries.pypi]` only to change a setting such as `confirm-timeout`; `kind` can be left out.
  - **Limits:** a custom registry with `kind = "npm"` or `kind = "pypi"` cannot be named in `publish-to` yet.
  - **Limits:** a custom npm registry's `url` only approves a package's `publishConfig.registry`.

  **Breaking:** `[registries.cratesIo]` used to configure crates.io. It now fails when the config loads with E325, and the message names the new spelling. Rename it to `[registries.crates-io]`.

  **Breaking:** `crates-io`, `npm` or `pypi` given another `kind` (for example `[registries.npm] kind = "cargo"`) used to load and then fail during a release. It now fails when the config loads with E334. Remove the `kind`, or give a custom registry another name.

  **Breaking:** A registry named `none` or `github-release`, or with characters other than letters, digits, `-` and `_`, used to load. It now fails with E325. Rename the registry.

  **Breaking:** `publish-to = ["nuget"]` used to load and then fail during a release. It now fails when the config loads with E330. Remove `nuget` from `publish-to`.

  **Breaking:** A release plan saved by an earlier version used to be read. It is now refused with E215. Run `callisto release plan` again.

  **Action:** Rename `[registries.cratesIo]` to `[registries.crates-io]` and remove `nuget` from `publish-to` before upgrading.
- **Publish to a private Cargo registry.** Name a `kind = "cargo"` registry in `publish-to` and Callisto publishes and checks that crate there instead of on crates.io.

  - **Why it matters:** crates for an internal registry can now be released with the same flow as every other package.
  - **How to adopt:**
    - Declare `[registries.<name>]` with `kind = "cargo"`.
    - Define its URL in `.cargo/config.toml`.
    - Set `publish-to = ["<name>"]` on the package.
    - Give the release job `CARGO_REGISTRIES_<NAME>_TOKEN` (the name upper-cased, `-` as `_`).
    - Callisto then runs `cargo publish --registry <name>` and `cargo info --registry <name>`.
  - **Limits:** a `url` on a Cargo registry is still rejected, because Cargo takes the URL from `.cargo/config.toml`. A name that is not a `kind = "cargo"` registry fails with E330.
- **`[[package-set]]` is folded into `[[package]]`.** One table now takes an exact name or a glob, and every field, `pre-major-inference` included, applies the same either way.

  - Why it matters: `pre-major-inference` on a `[[package-set]]` was ignored; on a glob `[[package]]` it now takes effect.
  - How to adopt it: rename each `[[package-set]]` to `[[package]]`; its `match` already holds a glob. A `match` with any of `*?[]{}` is a glob.
  - Limits:
    - An exact rule wins over any glob, then the first glob in declaration order. Fields are not merged across rules.
    - A renamed `match` with no glob character is now exact. It outranks globs, and for a private npm workspace root it makes that root a package.
    - `previous-tag-templates` names one package's old tags, so a glob that sets it is E338.

  **Breaking:** `[[package-set]]` is no longer a key. A `callisto.toml` that still has one fails with E325 and a message telling you to rename it.

  **Breaking:** the `package-set-matched-nothing` diagnostic code is gone. A glob that matches no package now reports `package-rule-matched-nothing`, the code exact rules already used.

  **Action:** rename `[[package-set]]` to `[[package]]` in `callisto.toml`, and match `package-rule-matched-nothing` in anything that read `package-set-matched-nothing` from `--json` output.

### Patch Changes

- **Retrying `version` finishes when its emitted decision is inside the workspace.** A run that wrote `--emit-decision` or `--emit-preview` into `.changeset` and was then interrupted no longer refuses its own retry with `E340`.

  - A hand edit to that file after the interruption is still refused.
- **Package directories with unusual names release correctly.** A package directory named with `*`, `?` or leading spaces is now read as exactly that directory.

  - Commit inference and the version commit no longer pick up a sibling such as `packages/odd-other` for a package in `packages/odd*`.
  - A commit message containing the U+001E control character no longer stops inference with `E026`.
  - Resuming an interrupted `version` run in a workspace directory with leading or trailing spaces resumes that workspace, not a similarly named sibling.
- **Large pnpm workspaces load much faster.** Relative `workspace:../path` dependencies are now resolved through one directory index instead of a scan per dependency.

  - At 800 packages with relative `workspace:` paths, `status` drops from about 4.9 s to 0.6 s, `version --dry-run` from 7.6 s to 0.8 s and `release --dry-run` from 6.3 s to 0.9 s.
  - No configuration change is needed. Dependency edges and warnings are unchanged.
- **`release-pr` JSON arguments report where a failure came from.** A relative `--decision` or `--snapshot` file is now read relative to `--cwd`, and a bad file no longer looks like a usage mistake.

  - Malformed inline or stdin JSON is still `E281`, exit 2, naming the flag.
  - A malformed file is `E238`, exit 1, naming the file; an unreadable file is `E213`.
  - `compose-pr-body --preview` follows the same rule: a malformed preview file is `E238`, exit 1, instead of `E281`.

  **Scripting:** treat exit 1 from a file argument as a data problem, not a bad invocation.
- **Fixed groups no longer leak provisional versions into dependency ranges.** When a fixed group aligned its members to a lower version than a member's own bump, a dependent's requirement could be rewritten to the provisional version, widening a range, or rejected (E319) for a version that was never released.

  - Rewrites and E319 now follow the group's final aligned versions, for Cargo, npm and Python.
  - If a run aborted with E319 naming a version your fixed group never released, re-run it.
- **Dual-published packages no longer hit a false cycle error.** A release of packages published to both Cargo and npm now plans when their dependencies point opposite ways in the two ecosystems.

  - Why it matters: crate `a` depending on crate `b`, with npm `b` depending on npm `a`, failed with `E104` although each registry orders cleanly.
  - Limits: a runtime, build or optional cycle among the published crates and packages, including through a dependency published only to the other registry, still fails with `E104`.
- **Tokenless PyPI publishing works when `PYPI_TOKEN` is empty.** An empty PyPI credential is no longer handed to `twine`, so it falls back to trusted publishing (OIDC) instead of failing on empty credentials.

  - Why it matters: workflows that map `PYPI_TOKEN` from an unset or blank secret now publish through trusted publishing.
  - How to adopt: configure a trusted publisher on PyPI and leave `PYPI_TOKEN` unset or empty.
- **Generated release workflows carry any valid branch name.** `callisto init` no longer truncates a default branch such as `release/next` to `next`, and no longer breaks the workflow YAML for branch names containing `,`, `#`, `]` or similar.

  - **Why it matters:** the push trigger and the action `branch` input now name the real default branch, so version PRs target the right base.
  - When init skips the workflow (for example, the release tag cannot be resolved), `callisto init --workflow` now adds just the workflow to an initialized workspace and leaves `callisto.toml` untouched. Before, it refused with E190.
  - **Limits:** generated branch names are always double-quoted in the workflow; `+` and `!` are escaped in the trigger filter.
- **Repositories with many foreign release tags on one commit are much faster.** When a package took over a name that another package once held, `status`, `version` and `release` no longer repeat the same history lookups for every tag on that commit.

  - At 50 such tags, `status` drops from 304 helper processes and about 3.0 s to 17 processes and 0.4 s. The count no longer grows with the number of tags.
  - No configuration change is needed. The tags are still reported as owned by another package, and the choice of last tag is unchanged.
- **The release preview links every change to its pull request.** A changeset whose file name holds non-ASCII characters or quotes, or whose commit subject holds a control character, no longer loses its pull request link in the release PR body and `version` preview.
- **Python requirements on an epoch version keep the epoch.** Releasing a Python package that sits in a PEP 440 epoch no longer rewrites a dependent's `>=2!0.4.8` to `>=0.4.9`, which silently accepted every epoch-0 version such as 99.0.0.

  - **Why it matters:** the rewritten range now admits the new release and still rejects the versions the original rejected.
  - `==`, `~=`, `>=` and `>=X,<Y` requirements write `N!` on every bound, including the upper bound.
  - **Limits:** a Poetry caret or tilde has no epoch form, so one that needs rewriting for an epoch release fails the run with E319.
- **The build-matrix release workflow now passes `NPM_TOKEN` and `PYPI_TOKEN` to npm and twine.** A token-based npm or PyPI publish from that workflow now authenticates, and a workflow with no token keeps working with trusted publishing.

  - `NPM_TOKEN` becomes an `.npmrc` entry that reads it, and `PYPI_TOKEN` becomes the twine username and password, as the simple workflow already did.
  - An unset or empty secret configures nothing, so npm and twine fall back to OIDC.
  - Tokenless publishing for npm and PyPI is documented in `docs/publishing.md`. npm trusted publishing needs Node 22.14 or newer and npm 11.5.1 or newer, and hosted OIDC publishing is not yet verified against the real registries.
- **A package published to both crates.io and npm no longer waits on the other registry's dependencies.** A Cargo-only dependency now orders only the package's crate, and an npm-only dependency only its npm package, so one registry's publish is not held back by the other's.
- **`version --dry-run` refuses where `version` would**

  A dry run now predicts the real run when an interrupted run left a checkpoint.

  - Why it matters: a dry run used to report a plan even when the checkpoint came from another workspace, or `HEAD`, the tags or Callisto had changed, where `version` refuses with E340.
  - Limits: a dry run still does not compare the files the interrupted run wrote, since it writes nothing.
- **Flit packages report their version.** A Flit `[tool.flit.metadata]` version is now read wherever a PEP 621 or Poetry version is, so a Flit project is no longer treated as having no version.
- **Prerelease reruns keep new work.** In a pre cycle, a commit or group change that arrives after a changeset was already applied now releases the next prerelease instead of being dropped.

  - The next prerelease keeps the severity the earlier changeset set, so a major cycle stays `2.0.0-beta.N`.
  - Fixed and linked group members and dependents of such a package are bumped with it.
  - A rerun with nothing new still plans nothing.
- **Release and registry lookups no longer fail when a GitHub or PyPI response body contains a blank line.** Such a reply, for example indented JSON, is now read whole instead of being cut at the last blank line.

  - **Why it matters:** the truncated body failed to parse, so the lookup errored instead of reporting the real state.
  - **How to adopt:** nothing to do; upgrade.
- **Equivalent package names are rejected as duplicates.** Two PyPI projects such as `My_Pkg` and `my-pkg`, or two crates such as `foo-bar` and `foo_bar`, can no longer both load and publish under one registry name.

  - **Why it matters:** a registry treats these as one project, so the second upload and its tag could never be valid.
  - Selectors follow the same rule: `pypi/my-pkg` now selects a package declared as `My_Pkg`, and `[[package]]` rules match the same way.
  - **Limits:** glob patterns such as `pypi/my-*` still match the spelling in the manifest.

  **Action:** if a workspace fails with E100 after upgrading, rename one of the two packages.
- **An interrupted `version` run resumes only with its own workspace's plan.** Running `version` again after an interruption now refuses with `E340` if the plan would come from any directory other than this workspace's recorded tree, instead of writing another workspace's bump, notes and changelog here.

  - Delete the checkpoint ref named in the error and follow the `E121` steps, as for any refused resume.
- Dependency updates
  - `callisto-graph` → `0.22.0`
  - `callisto-manifests` → `0.22.0`
  - `callisto-model` → `0.22.0`

## 0.21.1

_2026-11-16 · [compare](https://github.com/orin-dx/callisto/compare/callisto@0.21.0...callisto@0.21.1)_

### Patch Changes

- A changelog that already has a title such as `# Changelog` no longer ends up with two titles, and front matter stays on top.

  - Before, the first release written to a `CHANGELOG.md` titled `# Changelog` (or anything other than the package name) added a second `# <package>` title above it. A file that started with `---` front matter got the new title above the front matter, which stopped it being front matter.
  - Now the leading title is replaced by the package title, and front matter stays first.
  - You do not need to do anything. Changelog sections already written are not changed.
- A `pnpm.overrides` pin on a workspace package now follows the package's new version, as `overrides` and `resolutions` already did.

  - Before, `pnpm.overrides` kept the old version after a release, so pnpm kept installing the old package even though the dependency range had moved.
  - Now a plain range in `pnpm.overrides` is rewritten with the dependency, in a manifest that declares that dependency. Values that point elsewhere (`$name`, `npm:`, `catalog:`) are left alone.
  - Pins in a root `package.json` that does not declare the dependency are still not changed. If you pin a workspace package there, update it by hand.
- `callisto version` no longer crashes on a `pyproject.toml` whose `project` key is not a table.

  - Before, a file like `project = ""` made the version write panic with "index not found".
  - Now `version` stops with the missing-version error and changes nothing.
  - You do not need to do anything. If you hit it, make `project` a `[project]` table with a `version`.

## 0.21.0

_2026-11-15 · [compare](https://github.com/orin-dx/callisto/compare/callisto@0.20.0...callisto@0.21.0)_

### Minor Changes

- `callisto version` now finishes an interrupted run when you run it again.

  - Before, if a lockfile refresh failed (`E208`), a crash or Ctrl-C stopped it, or the decision or preview file could not be written, running `version` again was refused with `E121` and the half-applied changes had to be sorted out by hand.
  - Now `version` records its inputs before its first write and removes the record when it finishes. Running it again after an interruption plans from those inputs and completes the run, with the same result as a run that was never interrupted.
  - If `HEAD`, the tags, the workspace, or a manifest, `callisto.toml` or a changeset the run depends on changed in a way the interrupted run did not cause, it stops with `E340` and changes nothing, and tells you how to give up on the interrupted run: delete its checkpoint ref and follow the `E121` steps.
  - The record is a git ref, `refs/worktree/callisto/checkpoint/version`. It is not shown by `git branch` or `git stash list` and not pushed by `git push --all` or `--tags`.

### Patch Changes

- A package released because its dependencies changed now lists every one of them under "Dependency updates" in its changelog, each at the version it actually reached.

  - Before, only the first dependency that bumped the package was listed. A package with its own changeset got no dependency line at all, though its manifest pins were rewritten.
  - A fixed group could also leave the line one version behind the manifest (`b → 1.0.1` while the pin said `=1.1.0`).
  - You do not need to do anything. Changelog sections already written are not changed.
- `callisto init --artifact-target "a, b"` no longer writes a config that every later command rejects.

  - Before, a space after the comma stayed in the target (`" aarch64-apple-darwin"`), and the next command failed with `E197`.
  - Now the spaces are trimmed.
  - You do not need to do anything. If `init` already wrote a target with a leading space, remove the space in `callisto.toml`.
- An npm dependency written with a `v` prefix or `~>` (`"v1.2.3"`, `"=v1.2.3"`, `"^v1.2.3"`, `"~>1.2.3"`) is now tested against a bumped dependency, so its dependent is released and its range updated.

  - Before, these specs were treated as opaque: when the dependency moved to 2.0.0, the dependent was not bumped, not rewritten and got no warning, and kept pointing at the old version.
  - Now they behave like `1.2.3`, `^1.2.3` and `~1.2.3`. A rewritten spec is written without the `v` (`^v1.2.3` becomes `^2.0.0`) and `~>` is written as `~`.
  - You do not need to do anything.
- In pre-release mode, `callisto version` no longer lowers a package that already has a higher prerelease.

  - Before, a package whose changeset was already recorded in `pre.json` lost that bump on the next run. If a dependency or a fixed-group sibling then bumped it with a lower severity, it was recomputed from the starting version: `1.1.0-beta.0` became `1.0.1-beta.0`, a version older than the one already published.
  - Now the result is raised until it is not behind the current version, so that package goes to `1.1.0-beta.1`.
  - If no bump can get past the current version, for example after switching the pre-release tag from `rc` to `beta`, `version` stops with the existing version-regression error instead of writing an older version.
  - You do not need to do anything.
- Python dependencies written as `name (==1.0.0)` are now recognized, so bumping that dependency releases its dependents and updates the pin.

  - Before, the legacy parenthesized form was not seen as a dependency: the dependent was not released and its pin stayed old. The same pin written `name==1.0.0` already worked.
  - Now a bump of `name` to 2.0.0 patch-releases the dependent and rewrites the pin to `name (==2.0.0)`, keeping the parentheses.
  - A requirement like `name[extra] @ https://...` is now read with the URL kept out of the extras.
  - You do not need to do anything. If you had worked around this by rewriting pins to `name==1.0.0`, you can leave them.
- A Python dependency written as a wildcard (`lib==1.*`, `lib==1.2.*`) is no longer rewritten into an exact pin when `lib` is released.

  - Before, `lib==1.*` became `lib==2.0.0` on the next release, which silently turned a loose constraint into a hard pin. `lib===1.2.3` also became `lib==2.0.0`.
  - Now these ranges are treated like other forms Callisto cannot rewrite mechanically: if the new version is outside the range, `callisto version` stops with `E319` and changes nothing, as it already does for Cargo and npm wildcards.
  - If you hit `E319`, edit the range in `pyproject.toml` so it covers the new version, then run `version` again.
- A credential that contains another credential is now redacted whole from command output.

  - Before, secrets were replaced one after another in the order they were found, so if a shorter secret was replaced first (for example `abcd` inside `abcdefgh`), the rest of the longer one stayed visible in error output.
  - Now the longest secret is replaced first.
  - You do not need to do anything.
- `callisto release pending --limit 0` is now a usage error (exit 2) instead of reporting that nothing is pending.

  - Before, `--limit 0` examined no release commits and printed the same result as a workspace with no unfinished release.
  - Now `--limit` must be at least 1.
  - You do not need to do anything unless a script passes `--limit 0`.
- Fixes two checks that misbehaved when the Callisto workspace is a subdirectory of the git repository (`repo/ws`). Both compared repository-relative git paths with workspace-relative ones.

  - `callisto version` now refuses to run again with E121 (exit 1) after an interrupted run. If a first `version` staged a bump and you then restored the working tree to HEAD, the second run used to exit 0 with a misleading "No pending changesets" warning. This matches the behavior when the workspace is at the repository root.
  - `callisto release plan --from-release-commit` no longer fails with E165 "release-decision file was not written by this commit" for a valid release commit. Edits outside the workspace are still refused.
  - That command still cannot succeed from a subdirectory workspace. `release` requires the repository root to be the workspace root (E170), and it now reports E170 instead of the misleading E165.
  - You do not need to do anything, unless you hit either problem. If you want to release, move the workspace to the repository root.
- `callisto version --emit-decision <path>` now rejects a bad path before it changes anything, instead of failing after the workspace is already half-versioned.

  - Before, only the shape of the path was checked up front, and the file was written at the end. A path that was a directory or the workspace root (`.changeset`, `.`, the root), had a trailing slash, or was inside `.git` failed late with `E213` ("Is a directory", exit 1). By then manifests were bumped and staged and changesets deleted, and a rerun failed with `E121`.
  - A relative path through an in-workspace symlink that points outside the workspace wrote the file outside the workspace.
  - Now one check runs first, and it also covers `release plan --decision` and `release pending --decision`. All rejections exit 2 with nothing written:
    - `E225`: the path resolves outside the workspace.
    - `E226`: the workspace root, an existing directory, a trailing separator, anything under `.git`, or a path that cannot be resolved.
  - A new file under directories that do not exist yet still works.
  - If a script expected the late `E213` (exit 1) for these paths, expect `E225` or `E226` with exit 2 instead, and nothing is changed.
- `callisto version` no longer says "No pending changesets found in workspace" when it has just planned a bump inferred from commits.

  - With `release-trigger = "auto"` and a `feat:` commit after the last tag but no changeset file, `version` printed the plan (for example `cargo/a` 0.1.0 to 0.2.0) and then warned there were no changesets, which contradicted the plan beside it. It now prints only the plan.
  - `version --strict` turned that warning into an error and exited 1 on a valid inferred plan. It now exits 0.
  - The JSON `diagnostics` array no longer carries the `empty-changeset` diagnostic when the bump was inferred from commits.
  - When there is nothing to release (no changesets and no inferred bumps), the warning still appears, and `--strict` still fails on it. `status` is unchanged.
  - You do not need to do anything, unless a script relied on that warning (or the `empty-changeset` diagnostic) to detect inferred bumps. Check the plan output instead.
- Dependency updates
  - `callisto-graph` → `0.21.0`
  - `callisto-manifests` → `0.21.0`
  - `callisto-model` → `0.21.0`

## 0.20.0

_2026-11-12 · [compare](https://github.com/orin-dx/callisto/compare/callisto@0.19.0...callisto@0.20.0)_

### Minor Changes

- Every JSON field Callisto writes is now camelCase, so scripts see one naming style.

  - `version` and `snapshot` `--format json` reports: `reason.dep_kind` and `reason.dependency_to` are now `depKind` and `dependencyTo`.
  - Release plumbing files: the preview's `short_sha` is `shortSha`, and the receipt's `peeled_commit`, `tag_name` and `byte_length` are `peeledCommit`, `tagName` and `byteLength`.
  - A test now walks every report and file type and fails on a snake_case key.

  Breaking: scripts that read `reason.dep_kind` or `reason.dependency_to` from `version` or `snapshot` JSON must use `depKind` and `dependencyTo`.

  Action: keep Callisto and the release action on one version. A release preview or receipt written by 0.19 does not load in this version.
- Mistyped config keys and pre-release tags are caught where you make them.

  - An unknown key inside a `[[fixed-group]]` or `[[linked-group]]` block now fails with an error naming the key. Before, it was silently ignored.
  - `callisto pre enter` rejects a tag with a space, `!`, `/`, an empty part or a number with a leading zero such as `01` (E324) and writes nothing. Before, it wrote `pre.json` and `version` failed later with a confusing version error. Dotted tags such as `beta.1` still work.
  - `pre-major-inference = "false"` is rejected (E256). It was accepted as `off` but never documented; use `"off"`.

  Action: if a group block in `callisto.toml` carries a key Callisto does not recognise, remove it, and replace `pre-major-inference = "false"` with `"off"`.
- Each configuration mistake now has its own error code, so a script or a person can tell them apart.

  - E254 is retired. A bad `publish-to` is E330, `release-trigger` E331, `cascade.mode` E332, `changelog.layout` E333, a registry `kind` E334, `publish-url` on a non-PyPI registry E335, `url` on a Cargo registry E336, a registry timeout E337, and an unparsable package `match` E338. Before, all of these reported E254.
  - A registry `kind` that does not match the package's ecosystem is E339. Before, it reported E171, which means an internal defect, so it looked like a bug in Callisto.
  - Exit codes are unchanged.

  Breaking: scripts that match E254 for these values, or E171 for a registry kind mismatch, must match the new codes.
- Breaking: `version --emit-decision` and `release pending --decision` now reject a decision path outside the workspace, as `release plan` always did.

  - `version --emit-decision ../x` or an absolute path outside the workspace used to write the decision file there and exit 0. It now exits 2 with E225 (outside the workspace) or E226 (invalid path) and writes nothing.
  - `release pending --decision ../x` used to fail with exit 1 and a raw git "outside repository" error. It now exits 2 with E225 or E226.
  - `version --emit-preview` is unchanged, so a preview can still go to a temp file outside the workspace.
  - A workspace-relative path, such as the release PR action's `--emit-decision "$INPUT_DECISION_PATH"`, works as before.

  Action: a script that passes an absolute or `../` decision path to `version --emit-decision` or `release pending --decision` must use a path inside the workspace.
- Error codes now each name one condition, so a script can tell problems apart from the code.

  - `callisto.toml`: E111 is only a TOML syntax error. An unknown key is E325, and a value of the wrong type or a missing required key is E326.
  - `release pending --from`: a value that is not a full 40-character SHA is E327, and a valid SHA that is not a release commit on this branch is E328. Before, both showed E171, which means an internal defect.

  Breaking: scripts that match E111 to detect an unknown key or a wrong-type value, or E171 to detect a bad `--from`, must match E325, E326, E327 or E328 instead.
- The `version` JSON report's lockfile refresh result no longer has `success` or `exitCode`, and the `status`, `version`, `snapshot` and `matrix` reports now say `schemaVersion: 3`.

  - `success` was always `true`, because a failed refresh stops the command with error E208 instead of appearing in the report. `exitCode` only mirrored `success`.
  - Only the `version` report changed shape. The other three reports change just their `schemaVersion`, because they share one version number.

  Breaking: scripts that read `success` or `exitCode` from the lockfile refresh result of `version --format json` get nothing back. Check the command's exit code instead. A script that pins `schemaVersion` to 2 for `status`, `snapshot` or `matrix` must accept 3.
- Breaking: eight diagnostic codes that callisto no longer emits are gone from the JSON schema.

  **What changed**
  - `--format json` output never contains `napi-coordination-not-yet-supported`, `pre-major-inference-inert`, `changelog-section-not-found`, `changeset-read-error`, `git-discovery-failed`, `changelog-read-error`, `bare-rule-matches-multiple-ecosystems` or `publish-target-not-implemented`
  - The `DiagnosticCode` enum in the schema no longer lists them

  **Action**
  - Remove any match on these codes from scripts; a schema validator pinned to the old enum should be updated
- A private npm workspace root is no longer treated as a package.

  - A root `package.json` that is `private` and lists `workspaces` is skipped, so it stops appearing in `status` and in release plans. Many project templates give that root a version such as `0.0.0`, and until now Callisto listed it as a package even though it only holds scripts and tooling, is never published, and nothing depends on it by version.
  - `status` prints one line when it skips a root, so it never disappears silently.
  - To version the root anyway, add a `[[package]]` block to `callisto.toml` with `match = "npm/<name>"`, where `<name>` is the root's `package.json` name, such as `match = "npm/monorepo"`.
- Usage errors now exit 2, as the stability promise says, so a script can tell a mistake in the command from a failure in the workspace.

  - A bad or missing flag value that Callisto checks after parsing now exits 2, like a clap-level mistake always did. Examples: `add --package a:patch`, `add --package cargo/a:bogus`, `add` without `--summary`, `init` without `--yes` and without a terminal, `snapshot --tag` with a space, and `--dry-run` on commands that need an output file.
  - Also exit 2: an unknown package passed to `--package` on `add`, `matrix` or `release` (E102), an invalid `init --forge-repository` (E187) or `--product-package` (E189), a `release pending --from` that is not a release commit (E328), a repeated `--package` in a release selection (E169), an invalid `--decision`, `--preview` or `--snapshot` value (E281), `release execute` flags that contradict the intent (E232, E233), and a `release plan --artifact-repository` that does not match the config (E230).
  - The rule: exit 2 when a flag value or combination is rejected, exit 1 when a valid flag meets state that cannot support it. Failures about your workspace, config, git, registries or release intent (for example E188, E299, E219, E308) still exit 1, and so does the same value read from `callisto.toml`, a changeset or `pre.json`.
  - The JSON error envelope is unchanged.

  Action: a script that checks for exit code 1 after a bad argument must also accept 2. Checking for any non-zero code is unaffected.

### Patch Changes

- `callisto add` no longer writes a changeset that Callisto's own tools reject, and `status` JSON has the same fields for every package.

  - `add --package cargo/a:patch --package cargo/a:major` now fails with E329 and writes nothing. Before, it wrote both lines, and `status --check` then failed on the file.
  - `status --format json`: `lastTag` and `pendingSeverity` print `null` when there is none instead of being left out, so every package record has the same keys.
  - The `--strict` help for `snapshot` and `version` now says what the flag does: it turns warnings into errors, and graph errors abort either way.
- `version --emit-preview` is faster in large monorepos.

  - The check for packages that changed since their last release now asks git once for all packages tagged at the same release, instead of once per package.
  - In a test workspace with 150 changed packages, that went from 151 git calls to 4, and from 3.8 s to 1.0 s.
- A mistyped package name now gets a suggestion, so you can fix it from the error alone.

  - `callisto add --package cargo/libb:minor` adds ``did you mean `cargo/lib`?`` to the E102 error, with up to three close matches.
  - A wrong ecosystem is caught too: `npm/lib` suggests `cargo/lib`.
  - When nothing is close, the error is unchanged.
- Notes about packages Callisto skips are printed once per run.

  - Before, a command that loads the workspace more than once, such as `callisto init`, printed the same note up to three times.
  - This covers the notes for a crate with no version and for an ignored private workspace root.
- `callisto release` and the release PR are much faster in very large monorepos.

  - With about 1,500 of 1,800 packages releasing at once, `release --dry-run` starts 14 git processes instead of about 3,000: 8.1 s to 1.3 s in a release build, and 7.9 s to 1.6 s on a 20,000-commit history.
  - `compose-pr-body --publish-plan` no longer slows down quadratically as more packages release at once: 12 s to 1.5 s in a debug build at 1,800 packages.
  - The output is unchanged.
- `callisto release pending --format json` now carries the same envelope as every other JSON report.

  - The output gains `schemaVersion`, `command` and `dryRun`; the `pending` list and its fields are unchanged, so anything that reads `.pending[0].source` keeps working.
  - A failing `release pending` reports `command: "release pending"` instead of `"release"`, so a script can tell which subcommand failed.

  Action: if a script checks for `command == "release"` on a failing `release pending`, match `release pending` instead.
- `callisto status` and the release preview now see committed changes when your Callisto workspace is a subdirectory of the git repository.

  - `callisto status` reported `changedSinceLastTag: false` for packages that had commits since their last tag. It now reports `true`.
  - `callisto release --dry-run` no longer misses the warning for changed packages that have no changeset.
  - `callisto version` reads manifests and checks for pending changesets at HEAD correctly from a subdirectory workspace.

  Nothing to do. A workspace at the repository root was never affected.
- The release PR says which packages are versioned but not published.

  - Under "Merging will publish", a line such as ``Versioned, not published: `callisto-fixtures` (no publish target).`` names each package that is bumped but has nowhere to publish, such as a private package that moves with its fixed group.
  - Before, that package sat in the package table next to the ones that publish, with nothing saying it goes nowhere.
  - For scripts: `--emit-preview` output adds `publish.versionedOnly`, listing those packages. It is a new optional field, so existing readers and older preview files keep working.

## 0.19.0

_2026-11-10 · [compare](https://github.com/orin-dx/callisto/compare/callisto@0.18.0...callisto@0.19.0)_

### Minor Changes

- The release PR now links each change to the pull request that introduced it. The link, such as `#123`, sits next to the change, so you can open the discussion and review behind a line without searching for it.
- Changelogs group each release's changes by bump, so they are easier to scan.

  - Major, Minor and Patch Changes headings
  - The release date, plus a link to compare with the previous version when the GitHub repository is known
  - A package with no changes of its own, released only because its fixed or linked group was, gets one line saying so

  **Upgrading**
  - To keep the old single list, set `layout = "flat"` under `[changelog]` in `callisto.toml`.
- The release PR tells you what to expect before you merge.

  **What you see**
  - Changes grouped under Major, Minor and Patch, each titled by its first line instead of its file name, with long notes collapsed into an expandable block
  - A "Read before merging" block listing `Breaking:` and `Action:` notes, a `Breaking:` note whose bump is too low, and packages that changed but are not in this release
  - Where merging will publish each package, with a warning up front if the release would fail, so you find out before merging
  - Labels such as `callisto: ready`, `blocked` and `bump: minor`, so you can triage without opening the PR
    - Missing labels are created, and labels that stop applying are removed

  **Scripting**
  - `callisto version --emit-preview <path>` writes the release as JSON
  - `compose-pr-body --preview <path>` builds the PR body from that file
    - Relative paths resolve against `--cwd`
  - `compose-pr-body --publish-plan` adds the publish section; the release PR action already passes it

  **Upgrading**
  - Nothing to change. Start a changeset paragraph with `Breaking:` or `Action:` to have it listed.

### Patch Changes

- Relative file flags of `release` and `release-pr` now follow `--cwd`.

  - Before, they resolved against the directory you ran from.
  - If a script passes relative paths together with `--cwd`, make them relative to that directory or absolute.

## 0.18.0

- `callisto release plan --artifact-repository` without `--orchestration-revision` no longer fails as a usage error: a source with `[release]` fails with E231, and one without it ignores the flag.
- A private root `package.json` that starts with a byte-order mark is no longer listed as an npm package, which failed `status` with E013.
- `callisto completions` no longer offers a `help` subcommand at any depth, which `callisto pre` and `callisto release` do not accept.
- `callisto release --dry-run` now previews a release that builds artifacts when there is no `origin`, instead of failing with E170. A real release still needs one.
- A local `callisto release` could miss a package that changed since its version commit (E320) when an earlier package in the release spans more than one directory and had already changed. It now compares every directory of every package.
- With `--format json`, a failing `release plan`, `release execute`, `release artifact-manifest` or `release-pr` subcommand now reports its own `command` in the error, and every JSON error carries `dryRun`, like the success reports. The library crates change their public API with it (`format_error_json` takes the command and dry-run flag, and `GraphError::PreJsonRead` carries the path), so this release is a minor bump.
- The docs and specs now say what a bump does to a Cargo member that inherits its version (`version.workspace = true`): it gets a literal version of its own, and `[workspace.package]` is left as it is. E248, which no command emitted, is retired.
- `callisto init` now prints its warnings in text mode, such as the Changesets config keys it dropped, not only in the JSON report.
- The `setup-callisto` action now requires the release attestation to come from `refs/heads/main`, so an asset attested from another branch or a manually dispatched run no longer verifies.
- The generated matrix release workflow now checks out the release commit in its `plan`, `build-python` and `execute` jobs. A branch checkout left HEAD attached, so each of those commands stopped with E170 and the release could not run. An existing workflow needs `ref: ${{ github.sha }}` on those three checkouts.
- The napi group drift warnings now tell you to edit the group's members in `callisto.toml`. They used to say to run `callisto init`, which fails when `callisto.toml` already exists.
- Confirming an npm publish no longer times out with E157 for a restricted scoped package when the release action is given `NPM_TOKEN`.
- A release that publishes several npm packages no longer fails with E157 on a slow registry just because earlier publishes took long. Each publish now gets its full confirmation window from when it was issued, where before all of them shared one window that started at the first.
- `callisto release plan --from-release-commit` now checks the repository first, so a shallow clone fails with E266 and a SHA-256 repository with E265, not a lower-level read error.
- E115 now names the pre-release state file it could not read, including when `[changesets] dir` moves it.
- A successful `cargo publish` or `npm publish` is no longer reported as already published, and a failed `npm publish` counts as already published only when npm reports a version conflict, such as `E409` or `EPUBLISHCONFLICT`.
- `callisto release` no longer prints the version-control tool's error when it cannot read `origin` while checking for unpushed tags.
- A `url` on a `cargo` registry in `callisto.toml` is now rejected with E254. Callisto never routed cargo to it, so a release went to the registry in `.cargo/config.toml` or crates.io while the configuration said otherwise. Publishing an npm package with yarn when `callisto.toml` sets an npm registry `url` now stops with E168 before yarn runs, because `yarn npm publish` has no `--registry` and would have published to yarn's own registry; set `npmPublishRegistry` in `.yarnrc.yml` instead.
- Removes code nothing used, including five error codes no command emits any more (E008, E050, E253, E257, E258). The library crates lose the public items that went with it, which makes this a minor release.
- The release tag push names the full `refs/tags/` ref, so a branch with the same name as the tag can no longer make the push ambiguous.
- `callisto version` no longer drops the BOM or converts CRLF to LF in a Cargo workspace root manifest when it rewrites a workspace dependency. A changelog that only quotes a version heading (indented, or in a code block) no longer makes the release skip that version's entry. A package whose display name gains an ecosystem prefix keeps one title in its changelog. An npm `overrides` or `resolutions` value that is `$name` or has a protocol (`npm:`, `file:`, `catalog:`) is left as written.

## 0.17.0

- `release execute` given a manifest that seals Python files but no `--artifact-dir` now asks for the directory (E233) instead of telling you to drop both flags (E232).
- `release-pr commit-plan` now fails if a Git filter such as CRLF conversion changes a staged file's bytes, and rejects a staged symlink or submodule.
- A duration such as `confirm-timeout = "5é"` now fails with a clear error instead of crashing.
- `callisto version --emit-decision` no longer fails when a dependent is bumped because of a package published to both crates.io and npm.
- A Git failure while inferring versions from commits now stops `version` and names the failing command, instead of being skipped.
- A fixed-group package with no changelog section now gets generated release notes instead of borrowing the other members' entries.
- When other group members add entries to a release's notes, the package's own headings and paragraphs are kept, and a short entry is no longer dropped because it appears inside a longer one.
- With `--format json`, `error.path` now holds the file for init, apply, artifact, release-input and config errors that name one.
- A `[[package]]` or `[[package-set]]` `match` with a prefix other than `cargo/`, `npm/` or `pypi/` is now an error (E317).
- `pre exit` and `pre enter` now report E114, not E212, for a baseline that is not a valid version.
- Confirming a PyPI upload now stops at the registry's confirmation window, even when the index keeps asking to retry later.
- The release action's `pending_pr_label` input is removed; merged releases are found with `callisto release pending`, so nothing sets or reads that label. Delete the input from your workflow if you pass it.
- The setup action now fails, instead of installing the latest release, when it cannot list release tags to resolve its pinned version.
- `callisto status --check --strict` now fails on the same warnings as `callisto version --strict`, such as a napi target missing from its fixed group. Without `--strict` they stay warnings.
- A pnpm `workspace:*` dependency that matches no workspace package now warns instead of staying silent.

## 0.16.0

- Pinning a version over `version.workspace = true` keeps the comment above that line and the one after it.
- `version` now changes only the updated values in `package.json`, keeping inline arrays and objects in place for smaller release PR diffs.
- New `callisto release pending` lists merged release commits whose release never finished (a missing tag or an unpublished GitHub release), oldest first, so a release that stopped partway can be found and recovered. It reads the committed decision of each release commit and publishes nothing.
- Callisto now blocks a first release when the registry links the package name to another repository.

  - The error names that repository.
  - If the package moved and is yours, tag its version commit before retrying.
- Publishing with Yarn now honors `publishConfig.registry` without failing on an unsupported `--registry` flag.
- Release planning is about twice as fast in large workspaces, including with `--dry-run`.
- Empty snapshot tags, or tags containing spaces or `/`, now fail with a clear fix instead of producing a malformed version or an internal error.
- Poetry dependency updates now preserve nearby comments.
- `init` now explains that defaults apply when there is no configuration to write.
- npm ranges with spaced comparators are now recognized. If a new dependency version falls outside the range, `version` stops and asks you to update it instead of silently leaving the dependent unchanged.
- A crate's first release now checks for a description and a license or license file before publishing, avoiding a partial release.
- Generated changelogs and release PR details now keep blank lines clean around nested bullets.
- `release` now warns when a package's latest tag exists locally but not on `origin`, including in `--dry-run`. This exposes an unfinished tag push instead of reporting `Nothing to release.`
- Cargo dependency updates now keep comments immediately above a version, including shared entries in `[workspace.dependencies]`.
- `release --dry-run` now returns its plan in a few seconds when an optional registry name check cannot respond.
- `init` now supports repositories with all packages in subdirectories and no top-level manifest.
- A release note that contains a heading line, or a code block opened on a bullet, is no longer cut short or run on into the older versions when it is shown or published.
- Release notes no longer stop at headings inside code blocks or indented list items. Changelogs with a byte order mark no longer gain a duplicate title.
- Callisto's GitHub release workflow can finish an interrupted release after `main` advances.

  - It resumes from the merged release PR's commit.
  - It finishes older pending releases before preparing the next release PR.
- Python `~=` dependency updates keep the original precision: `~=1.2` becomes `~=2.0`, leaving later 2.x releases eligible.
- Named Cargo registry tokens now reach Cargo only. Git, the GitHub CLI and other publishing tools no longer inherit them.

## 0.15.0

- `callisto init --yes` now works with no other flags: packages version independently unless `--versioning fixed` is given, and a GitHub repository gets the release workflow unless `--no-workflow` is given. A single package is no longer asked how to version. If the unrequested workflow cannot be built, such as offline, `init` skips it with a warning instead of failing. After writing the workflow, `init` lists the repository secrets to add and the first commands to run, and the publishing guide has new sections on first publishes and on pulling a release.
- The GitHub release of a package in a fixed group now lists the changes recorded against the group's other members, each marked with its package, instead of only its own changelog section.
- A generated build matrix builds `x86_64-apple-darwin` on `macos-latest`, since GitHub has retired the `macos-13` runner it used. The proto plugin now installs the Intel macOS and arm64 Linux release binaries.
- A changeset with an entry that names no package in the workspace, such as a typo or a removed package, now applies none of its entries and says so. Before, its other entries were applied and the file stayed on disk, so every `version` run bumped those packages again. A Cargo crate with no version, such as an xtask, no longer stops every run with E013: it is skipped with a note.
- A release commit is now checked for what else it changes. Verification (E165) refuses a version commit that touches any path other than manifests, lockfiles, changelogs, changesets, `pre.json` and the decision file, so a release pull request can no longer carry a change to source, a build script, `.npmrc` or `.cargo/config.toml` under the cover of a bot-authored diff. Move such edits to a separate commit.
- The leftover `[init]` and `[release.profiles]` tables in `callisto.toml` are removed, and a config that still has one now fails to load, naming the key; move a profile's `forge-repository` to `[release]`. The no-op `setup_git_user` action input is removed, and the setup action no longer falls back to building unreleased `main` when a release cannot be installed. The job's OIDC request variables now reach only the package-manager tools, not cargo, git or gh.

## 0.14.2

- A release no longer waits past its confirmation window when a registry keeps asking to retry later. The run now gives up when the window ends, as the error already said.
- The help for `add --package` and `matrix --package` now shows the `ecosystem/name` form they require, and the contributor and publishing guides match.

## 0.14.1

- Release tags now record the package that made them and the git tree of each of its directories in the tag message, as Callisto-Package and Callisto-Tree lines. Nothing reads them yet, and tags without them keep working.
- Waiting for npm packages to appear is now one window of confirm-timeout for the whole release: a package that shows up along the way no longer restarts it, and the time spent checking the registry counts, so a slow registry cannot stretch the wait to several windows.
- `status`, `version` and `release` skip two history reads for tags made by a recent release. They still read them for every other tag, so older and hand-made tags behave as before.

## 0.14.0

- After publishing, Callisto looks for a new npm version right away and then at 15 seconds, 45 seconds, 2 minutes and 3 minutes, instead of every 30 seconds, so a release makes about five looks per window rather than seventeen. The window and `confirm-timeout` are unchanged.
- A release no longer stops with E319 when a dependent's range already covers the new version but cannot be raised, such as `*` or a bare Python requirement. A range that a rewrite would leave excluding the new version, such as `<2.0.0` for 2.0.0, now fails with E319 instead of being published.
- A `[[package]]` or `[[package-set]]` rule is now matched against a package's name in the rule's own ecosystem. For a dual Cargo and npm package whose npm name differs, such as the napi package `@orin-dx/michi` in a directory called `michi-node`, `npm/michi-node` used to apply to it silently while a `[[fixed-group]]` rejected the same spelling. It now matches nothing, the matched-no-packages warning suggests `npm/@orin-dx/michi`, and a group member's E108 does too.
- A `[registries.<name>]` entry for a custom registry must now set `kind` to `cargo`, `npm` or `pypi`; without it Callisto fails with E321 instead of silently reading the registry as npm. The built-in `cratesIo`, `npm` and `pypi` entries may leave it out and keep their own kind, so `[registries.cratesIo]` with only a `confirm-timeout` no longer turns the crates.io registry into an npm one.
- A release of several npm packages now waits for the registry once instead of once per package. Callisto publishes the npm packages back to back, a package after the dependency it follows without waiting for the registry to show that dependency, then looks at all of them together until each version is visible. Tags, GitHub releases and uploads still wait until every npm version they follow is shown, so nothing is announced early. A release of eight npm packages that took eight waits of up to six minutes now takes one. Cargo and PyPI publishes are still confirmed one at a time.
- status, version and release --dry-run read tags and manifests in a handful of git calls instead of several per package, so they take well under a second on workspaces with hundreds of packages.
- Workspaces with thousands of packages load and plan about a quarter faster: manifests are read and parsed on several threads, and package name lookups no longer slow down as the package count grows.
- A local release no longer tags a published version onto code that was never published when the package inherits its version from the workspace, has more than 100 edits to its manifest, or was merged after unrelated commits; a registry that cannot be read now stops the release. Signed commits no longer break change detection when log.showSignature is set.
- status decides whether a package changed since its last tag by comparing its directories with the tagged ones, so it takes a fraction of a second however many commits the repository has, and a change that was later reverted no longer counts as a change.

## 0.13.0

- The release pull request no longer says "All changes are backward compatible" when a package is below 1.0.0 and gets a minor bump. It says that minor bumps below 1.0.0 can include breaking changes and to read the changes first.
- A registry in callisto.toml can set `publish-timeout` (for example `publish-timeout = "5m"`) to change how long one publish command may run before Callisto stops it with E025. The default stays 15 minutes.
- When a run adopts a Cargo or npm version that is already published, Callisto now warns if the registry records a different repository for it than this repository's origin, since the name may belong to someone else's package. It still adopts the version. A registry that records no repository, and PyPI, are not checked.
- Release binaries are now published for Intel macOS (`x86_64-apple-darwin`) and arm64 Linux (`aarch64-unknown-linux-gnu`) as well as the existing three, and the `setup-callisto` action downloads them on those machines instead of building from crates.io. An older release without the new asset still installs from crates.io.

## 0.12.0

- A `pypi` registry in `callisto.toml` can set `publish-url` when its upload endpoint differs from its simple index: Callisto reads releases from `url` and uploads to `publish-url`. Without it, `url` serves both, as before.
- A failed npm, Cargo or PyPI publish now shows what the publish tool printed to standard output, not only standard error. pnpm prints its errors there, so a failed pnpm publish used to end with `npm publish failed (exit 1):` and nothing after it. The output also appears live in the release log while the publish runs, instead of only after it ends.
- A release whose changelog exists but cannot be read now fails planning with E125 naming the file, instead of publishing generated notes in place of the changelog the release PR reviewed. A missing changelog, a missing version section and an empty section still fall back to generated notes, with the notice.
- A package that takes a name from a renamed or removed package, including one in another ecosystem, no longer takes over that package's pre-release baseline or release tags, so it is no longer skipped as already released. `status` says which tag was rejected and points to `previous-tag-templates`.
- A `[[fixed-group]]` or `[[linked-group]]` that lists one package under two of its names, such as a Cargo crate and its npm name in a dual package, is now rejected with E250 instead of being accepted silently.
- When a release stops because a registry or forge could not be observed (E176) or a publish is not yet visible (E157), the error names the operation in words, such as "tag of cargo/demo 0.10.0" or "registry publish to internal of npm/demo 1.0.0", and ends with the most recent failed command and the last 20 lines or 2 KiB of its stderr, with credentials redacted.
- A release no longer stops with E157 when npm shows a published version late. After each publish Callisto now waits for the version to appear, up to 6 minutes for npm and PyPI and 2 for Cargo, instead of about 30 seconds, and the wait applies to a rerun that finds the version already published. A registry that is slower can set `confirm-timeout` on its `[registries]` entry in callisto.toml, for example `confirm-timeout = "10m"`.
- `callisto version` now warns about a changeset entry that names a package that is not in the workspace, as `status` already did. The changeset stays on disk, and its other entries are applied again by the next `version` run, so fix or remove the entry.
- Inference from commits now stops with E315 in a shallow clone instead of planning a smaller bump from the history it can see. A workspace table written inline or with dotted keys is recognised as a Cargo workspace root, and a pnpm workspace is published with pnpm even where its lockfile is not committed. An unreadable `src/bin` no longer hides a binary from `callisto init`, and the napi target check reads the main package's own `package.json` wherever it is.
- `callisto --help` describes Callisto as a release manager for Cargo, npm and Python workspaces instead of Rust workspaces only.
- In pre-release mode, `version` no longer bumps a package again when its only changesets are already recorded in `pre.json`: a rerun with nothing new changes nothing, and `status` stops reporting it as pending. A new changeset produces the next prerelease. `release-pr decide` now refuses pre-release mode with E318 and a local-release fix, instead of opening a pull request that cannot release.
- npm prereleases now publish under the tag their version names: `1.0.0-beta.2` goes to `beta`, `2.0.0-rc.1` to `rc`, and `next` remains the fallback, instead of every prerelease landing on `next`. `release` now refuses a version that `callisto snapshot` wrote (E169), so a snapshot is never tagged or published.
- Workspaces below the repository root, such as `native/` or `rust/`, are now supported for Cargo, npm, pnpm and uv. A nested workspace decides which packages beneath it are packages by its own `members` and `exclude`, `workspaces`, `pnpm-workspace.yaml` or `[tool.uv.workspace]`, and a private versionless `package.json` that holds one is not a package. Cargo members inherit `version.workspace = true` and `{ workspace = true }` dependencies from it instead of failing with E313. `callisto version` refreshes and stages the lockfile nearest to each package, and a release commit is verified against it. A nested npm workspace without a lockfile publishes from its own directory, a lockfile beside a package no longer takes it out of its workspace, and `npm view` and a publish by directory run in that directory, so the version looked for and the version published come from the same `.npmrc`. A package that moves to a different `package.workspace` between two commits is verified against each commit's own workspace, an interrupted-run check finds a staged bump in the workspace the package named at `HEAD`, and a directory that cannot be opened for syncing after a write is reported instead of skipped.
- An error from a failing `git` or other helper command run while versioning no longer prints a credential that the command echoed, such as a token in an authenticated remote URL. Registry tool output shown in errors and the CI log also hides more credential shapes: `npm_`, `ghp_` and `github_pat_` tokens, PyPI API tokens, `Bearer` values and `.npmrc` auth lines, and the value of any environment variable named like `*_TOKEN`, `*_SECRET` or `*_PASSWORD`, even when it is not one of the variables Callisto reads itself.
- A directory that holds both a Cargo or npm manifest and a Python manifest now fails with a message that names the grammars in a fixed order and says to put the Python package in its own directory.
- A library that ignores its `Cargo.lock` can release again: `callisto version` refreshes the lockfile but no longer fails trying to stage it. A changelog or manifest that a `.gitignore` ignores now stops `version` before anything is written, naming the file, instead of failing after the edits. Two `callisto add` runs at the same moment can no longer replace each other's changeset.
- Package references now take the form `ecosystem/name`, such as `cargo/foo`, `npm/foo` or `pypi/foo`. The colon form, such as `cargo:foo`, is rejected with E316 naming the slash form, in `--package`, changeset entries, `pre.json` keys, group members, package rules, and the product and artifact packages. A bare name is rejected with E317 showing the form to write, in `callisto.toml` (a group, a `[[package]]` or `[[package-set]]` `match`, a product or artifact package) and in `callisto add --package` and `callisto matrix --package`, so a name can no longer become ambiguous when a package in another ecosystem later takes it; `release --package` already required it. A package-set glob names one ecosystem, so a rule for several ecosystems is one rule each. Changeset entries and `pre.json` keys keep native names.
- `callisto release` now stops with E320 instead of tagging a version that is already on the registry onto a later commit. After a run that stopped between publishing and tagging, a rerun on a newer commit that changed the package names the commit that set the version; checking that commit out and running `callisto release` again adopts the published version and tags it there. The check follows the commit that set the package's own literal version, so a version inherited from the workspace is not covered.
- The `status`, `version`, `snapshot` and `matrix` JSON reports now name every package `ecosystem/name`, such as `cargo/foo`, for its primary ecosystem, whether or not another ecosystem shares the name. This covers bumps, cascade reasons, diagnostics and the `matrix` map keys. These four reports now carry `schemaVersion` 2; the other reports still carry 1. Text output follows. Changeset entries, `pre.json` keys and default tags are unchanged.
- `callisto schema` now prints JSON Schema draft 2020-12: shared definitions live under `$defs` instead of `definitions`, and a fixed string variant is written as `const` instead of a one-element `enum`. The shapes the schemas accept are unchanged.
- A Poetry caret or tilde dependency on a Python package released together with it, such as `core-py = "^0.1.0"`, is now rewritten to cover the new version instead of being left behind with a warning. A range that spans a single minor, such as `core-py>=0.1.0,<0.2`, stays one minor wide (`>=0.2.0, <0.3`) instead of widening to the next major.
- `status` now warns when a package has a pending release inferred from commits but no changeset names it. The release pull request reads changesets only, so it would never release that package. `status --check --strict` fails on it.
- The release workflow `callisto init` generates for a simple workspace now runs one release at a time, so two pushes to the default branch in a row no longer race to tag and publish the same versions.
- `version` and `snapshot` now stop with E319 before writing anything when a dependency range that consumers install would keep excluding the new version cannot be rewritten, such as a Cargo `>=1.2.0, <2.0.0` range after a major bump. It used to warn, release the dependent anyway and leave an unresolvable range. An npm range with a prerelease clause, such as `^2.0.0-next.0` left over from a prerelease cycle, is now rewritten like any other (`^3.0.0`). Dev dependencies still only warn.
- A package published to several registries now orders each distribution on its own. A dependent follows only the distribution it depends on: a Cargo dependent follows the crate and an npm dependent follows the npm package, so a failed publish in one ecosystem no longer holds back dependents in the other. A product's GitHub release is no longer made public before the registry publishes of a plugin package whose asset it carries have finished. `callisto release --package` on one distribution, such as `npm/dual`, releases every distribution of that package, so its shared tag and GitHub release no longer follow a single publish. An intent planned by an older version is rejected as stale and needs `release plan` again.
- The published crates now declare their minimum Rust version, keywords and categories, and no longer ship their test files, so crates.io shows the right metadata and installs download less.

## 0.11.0

- A Python release that stopped partway is completed on rerun. Only the files PyPI lacks are uploaded, and the release counts as published only when both the wheel and the sdist it builds are on the index, so no tag is created for a half-published release. Uploads name their files instead of a dist glob, so a stale dist directory is no longer published.
  
  Breaking: `callisto_graph`'s `registry_argv::pypi_publish_argv` is replaced by `pypi_build_argv` and `pypi_upload_argv`.
- A package that sits behind a symbolic link is now rejected with an error naming it, because Git cannot stage a change to a file beneath a link and the version bump could never be committed. A link that holds no package is ignored, and a link can be skipped by listing it in a `.gitignore` under the workspace root.
- A failed Git lookup is now an error instead of "nothing there". A broken or missing repository used to read as no tags, no such ref, no file at that revision or no matches, so `status` and `version` could plan from the wrong history without saying so. Only Git's own "not found" answer counts as absent now, a tag that is listed but does not resolve to a commit stops the run, and `status` warns once about each tag that matches a package's tag template but is not a version.
- Generated release workflows now install the Python build and upload tools they need. A workspace that publishes to PyPI no longer depends on `twine` being preinstalled on the runner.
- A package published to both Cargo and npm now gets its tag and GitHub release only after both publishes succeed, instead of after the first.
- `callisto add` no longer overwrites an existing changeset when it draws a name that is already taken, and a file Callisto rewrites keeps its permissions (it was left owner-only). A command whose output was cut short because a background process kept its pipes open is now an error instead of a success with empty output. Workspace globs written as `./packages/*` or `packages/*/` now match the same directories as `packages/*`.
- A package published to both Cargo and npm now gets one git tag and one GitHub release. A release that also uploads assets, which failed to plan with a repeated artifact slot, now plans and runs.
- A PyPI token or npm config token that a publish tool echoes in an error is now redacted from the output, like the other registry tokens.
- Callisto now stops, naming the file, when a workspace manifest is malformed instead of guessing which packages it contains. An unreadable or unparseable root `Cargo.toml`, `pyproject.toml`, `package.json` or `pnpm-workspace.yaml`, and a `members`, `exclude`, `workspaces` or `packages` entry that is not a valid list of globs, fail the command; before, they silently admitted every directory, so vendored copies and excluded crates became releasable packages. Locating the workspace root also no longer skips a malformed manifest and settles on a different root.
- **A Cargo dependency declared in several tables is followed and rewritten in each**
  
  A dependency declared more than once, for example in `[dependencies]` and in a `[target.<cfg>.dependencies]` table with different constraints, now cascades to its dependent and is rewritten in every table when the package it names is released. Before, only the first declaration was updated and another one kept a stale constraint. A target declaration whose range still covers the new version now has its lower bound raised, as a plain declaration does. A Python requirement declared more than once, in the project dependencies, in several extras, in Poetry's table or under different markers, is followed and rewritten in each place by its own constraint, so a loose line such as `lib-py>=0.1` has its floor raised to `>=0.2.0` rather than being skipped.
  
  Breaking:
  - `callisto_model`: `DependencyEntry` and `DepEdge` gain a `locator: DepLocator` field naming the table a declaration lives in. `DepLocator` is a `#[non_exhaustive]` enum, `Unspecified` (the default, for npm), `Cargo` or `Python`: build it with `DepLocator::cargo` or `DepLocator::python`. The new `DepContainer` names the Python table. A writer given a locator for another ecosystem returns `DependencyNotFound`.
  - `callisto_manifests`: `Manifest::update_dependency_spec` takes the declaration's `&DepLocator` after the dependency kind.
  - `callisto_graph`: `RewriteKey` gains a `locator` field.
- Yarn classic's `"workspaces": { "packages": [...] }` form is now read for workspace membership, and a root Cargo workspace that cannot be loaded for version inheritance is reported instead of silently dropping the packages that inherit from it.
- Callisto no longer plans a release from a workspace it could only partly read. A package whose manifest cannot be opened (for example a member that inherits its version from a Rust workspace Callisto cannot find) used to keep no publish target and no dependency edges, so it never published and its dependents never cascaded, without a message. Every command now stops with a coded error naming each such manifest.
- A release workflow that builds Python distributions in a job without registry credentials now publishes exactly those files. The generated build-matrix workflow gains a `build-python` job, the manifest records each file's name, size and sha256, and a file PyPI already holds under a sealed name with different bytes stops the release before any upload. Python builds also set `SOURCE_DATE_EPOCH` to the release commit time.
- callisto status now reads a changeset's package names the same way callisto version does. A package named by a non-primary manifest's own name resolves, a qualified name for an ecosystem the package lacks is reported as unknown, and a name that two packages claim is ambiguous, so status --check no longer passes a changeset that version will not consume.
- A release now stops with a clear error when git cannot read the local tag state, for example a corrupt or unreadable repository, or when npm cannot be reached or rejects the version lookup, instead of treating the version as unpublished and attempting to publish or tag. npm 8 and later still report a missing version as unpublished.
- A file Callisto cannot read or look up is now reported instead of treated as missing. An unreadable package manifest, `callisto.toml`, `pre.json` or changelog, a changeset it cannot inspect, and a failed directory sync after a write now stop the command with the file named, where before the package, config, changeset or durability guarantee was silently dropped.
- A release that stops because a provider could not be observed now says why: the HTTP status the registry or forge answered, a failed command, an answer it could not understand, or a timeout.
- `version` now checks every file it is about to write before it writes the first one. A manifest that is missing, unreadable, a directory, in an unwritable folder, or reached through a symbolic link Git cannot stage stops the command with every such file named and nothing changed, instead of failing partway through and leaving some manifests already bumped.
- A pre-release state that records two different starting versions for one package, for example an old bare key and its qualified key, now stops with an error naming both keys and versions instead of silently keeping one.
- A package keeps its release history when its directory moves, when it gains a higher-priority manifest beside a same-named package, or when a same-named sibling is removed. Before, the last release was reported as none, or an older release was chosen over a newer one, so already-released work could be released again.
  
  Breaking:
  - `callisto_graph`: `TagIndex::build` takes the workspace's `&IdentityIndex` after the graph.

## 0.10.3

- A release rerun adopts a local tag whose message has several paragraphs or a signature, instead of failing while reading it.
- A rerun after a failed tag push now completes the release. A tag that exists on the release commit no longer hides unfinished work: the push, GitHub release and any other missing steps are performed and the receipt is written.
- The generated build-matrix release workflow builds and places napi addons only for packages in the release. An unrelated or misconfigured napi addon no longer adds builds or fails the plan job of a release that does not include it.

## 0.10.2

- Releases that ship artifacts no longer fail with E140: the GitHub CLI that checks attestations and publishes the release keeps its own token instead of running unauthenticated.

## 0.10.1

- Generated npm and PyPI releases configure native registry authentication for publishing without exposing credentials to Python build backends.
- GitHub Actions honor requested Callisto versions; building checkout source requires source: local.
- Versioning refreshes and stages lockfiles for every package manifest and dependency declaration it updates, including dual Cargo and npm packages.
- Release decisions verify effective package versions from the selected commit, including versions inherited from Cargo workspace metadata, and only treat direct-child changeset Markdown files (excluding README.md) as consumed changesets.
- Interrupted version runs retain release inputs until generated changes and their removal are safely staged, prevent unsafe retries, and explain how to inspect staged work and finish recovery.
- Version and snapshot updates recognize Cargo aliases and equivalent Python distribution names while preserving dependency declaration spelling.
- CLI JSON schemas accurately describe the string values emitted for versions, package identities, and digests.
- Pre-release baselines are validated using each package's native version syntax, including when packages share a name or have been promoted to ecosystem-qualified ids.
- npm version ranges with `||` alternatives are understood for dependency coverage; pnpm workspace aliases, relative references and explicit ranges are resolved and updated without changing their protocol or dependency names.
- Python dependencies pinned in `[project.optional-dependencies]` extras are now followed: bumping a package releases the packages that pin it in an extra and rewrites the pin, instead of leaving stale published metadata.
- Durable release plans read Python package versions using PEP 440 semantics.
- The release PR refreshes reliably when the forge is slow to show the moved branch, instead of failing with E148 after the branch has already been updated.
- Generated artifact workflows include every supported Cargo binary; npm and Python executables remain registry releases unless a custom workflow builds their artifacts. `callisto init` now reports E304 when an npm or Python executable is chosen as the product package, and suggests `--no-workflow` for a registry-only release.
- Cargo dependencies declared under `[target.<cfg>.dependencies]` are now followed: bumping a package releases its target-specific dependents and rewrites their pins, instead of leaving a stale pin that broke the workspace.
- Automated release PRs can refresh using generated decisions without rejecting their own branch updates.

## 0.10.0

- Output that explains why a package is released reports `release-trigger`, fixed groups, linked groups, the tag template and pre-major inference as configured when you set them, instead of "(default)".
- `snapshot` works for PyPI packages: their snapshot version and dependents' specs use PEP 440.
- Git errors that came from parsing git's own output now have specific codes and help text, instead of one generic git error code.
- release, release plan, release execute, release artifact-manifest, and release-pr's JSON output now carry schemaVersion, command, and dryRun fields like every other command's JSON output.
- `callisto release-pr verify` accepts `callisto release-pr decide --format json` output as-is again, so the release action can open and update the release PR. 0.9.0 failed with E281.
- Adding a package with the same name in another ecosystem needs no configuration: the existing package keeps its release history, tags and changelog, and new tags use the qualified name (`cargo/foo@1.1.0`). A pre-release cycle started before the new package keeps working. A changeset that names a now-ambiguous `foo` fails with E103 and shows the qualified form to write.
- init now names the exact file it failed to write when a write fails, instead of a pathless error.
- In pre-release mode, packages with the same name in two ecosystems (`cargo/foo`, `npm/foo`) keep separate starting versions in `pre.json` instead of sharing one.
- `callisto release` no longer fails with E167 when GitHub is slow to show a release or asset it just created, uploaded or published; it waits up to a minute.

## 0.9.0

- callisto release --dry-run and callisto release plan now include a diagnostics array in their JSON output when an artifact owner package is selected without its product package, instead of only printing a stderr warning.
- callisto version now refreshes npm, pnpm, yarn, bun and pdm lockfiles by default (in addition to Cargo, uv and poetry), opt out with --no-refresh-lockfiles; a failed refresh now stops the command with a coded error naming the lockfile and command
- A dependent released in the same run has its spec on a bumped internal dependency raised to the new version, even when the old spec still covers it.
- Generated release workflows pass the detected default branch to the release-PR action, and `init` now resolves it from a live remote query or the checked-out branch when `origin/HEAD` isn't set locally, instead of silently defaulting to `main`.
- **Git runs through the system `git` binary only**
  
  The in-process gitoxide backend is gone; every Git read and write already had to work through the `git` binary the CLI requires. Commit inference keeps a commit that touched a package even when a later merge discarded its change (`git log --full-history`), matching the removed backend. An annotated release tag made with no Git identity configured takes the target commit's committer as its tagger.
  
  Breaking:
  - `callisto_model::vcs` (was `callisto-vcs`): removed `GitRepository`, `ShellGit`, the `GitDataSource` trait and the revwalk visit counter. `GitAccess::discover(root, runner)` is now `GitAccess::new(root, runner)` with inherent methods.
  - `callisto_model::vcs`: `commits_since` with an unresolvable `since` ref returns `VcsError::RefNotFound` (was `VcsError::Git` from the shell path).
- Shell completions no longer offer hidden plumbing subcommands, at any nesting depth
- snapshot rewrites every dependency spec the snapshot version falls outside of, so cargo metadata resolves after a snapshot
- Loading a workspace now fails with a clear error naming both directories when two of them declare the same ecosystem and name, instead of silently routing dependency edges to the wrong package.
- Fixed groups compute their shared version from the highest member version when no member is tagged, support PEP 440 versions, and follow pre-release mode. Before, an untagged group could be bumped down to 0.x.
- `callisto init` can generate `.github/workflows/callisto-release.yml` (the workflow path release artifact attestations are bound to) for a workspace with no napi/maturin platform packages and no shipped release artifacts: interactive question or `--workflow`/`--no-workflow` (mutually exclusive), refuses to overwrite an existing file (checked before the preview, including under `--dry-run`). After writing the file, init prints that a merge to the default branch publishes, so that branch should require pull requests and reviews. JSON output carries the same text as a `workflow-merge-publishes` diagnostic with the new `info` severity. The generated file is two jobs (`version-pr`, `release`) under 40 lines, triggered on push to the detected default branch, with per-job permissions and secrets wired per detected ecosystem (`CARGO_REGISTRY_TOKEN`, `NPM_TOKEN`, `PYPI_TOKEN`; npm workspaces also set `NPM_CONFIG_PROVENANCE` so publishes carry provenance), pinned to `orin-dx/callisto/.github/actions/callisto-action@<commit>` -- resolved from the `callisto@<version>` release tag, since a GitHub Actions `uses:` ref is split at the *last* `@` in the string, so the tag can't be written into `uses:` directly.
  
  `callisto-action` gains a `mode: version-pr | release` input (default `version-pr`, unchanged behavior); `mode: release` installs Callisto and runs `callisto release`, filling `published`/`publishedPackages` from its receipt. An invalid mode fails naming the accepted values. Its environment-setup step no longer references sibling action `setup-callisto` through `uses:` (`$/` and an external `owner/repo/path@ref` both resolve against whichever ref invoked the *top-level* workflow, not necessarily this action's own) -- it now calls `setup-callisto`'s install script directly by `github.action_path`, so it always uses its own checked-out ref, including when invoked from another repository's workflow.
- Workspace discovery no longer silently drops or misattaches packages: a manifest that fails to parse now fails with a clear error naming the path when it's a real workspace member, and warns otherwise; root detection asks git itself instead of hand-walking for .git, so GIT_DIR and worktrees are respected, and it reads [workspace]/[package] as real TOML tables instead of matching the text (a commented-out mention no longer counts); a platform package sitting beside its own Cargo.toml or pyproject.toml is never misattached to an unrelated owner; and a [[package]] rule that matches no packages gets a warning, matching the existing [[package-set]] one.
- Every add/version/schema/pre/release-pr error now carries its own code and help text instead of a generic message; release-pr decide/verify report the exact invalid-branch or duplicate-pull-request code instead of a plain string when reading a snapshot or decision from a file, inline JSON, or stdin.
- callisto init and callisto release --dry-run in a repository without an origin remote no longer print a stray git error about the missing remote.
- **`callisto init` asks for intent and previews the first release**
  
  `init` prints what it detected (ecosystems, packages, `origin`, last tags, binaries), then asks only for versioning mode and, when a package builds a binary, whether to ship binaries (product package, GitHub repository, target triples). It shows the resulting `callisto.toml` and the first release plan from the same derivation as `release --dry-run`, then writes after confirmation. Non-default tag conventions (`{name}-v{version}`, `{name}-{version}`, `v{version}`) are detected and kept. Non-interactive: `--yes --versioning <fixed|independent>`, plus `--artifact-target`, `--forge-repository`, `--product-package` to ship binaries. In a repository with no commit yet, `init` writes the config and skips the preview.
  
  Root discovery stays inside the Git repository: the nearest workspace manifest wins, otherwise the outermost package manifest (`Cargo.toml` with `[package]`, `package.json`, or `pyproject.toml`), so a single-package repository works for every command and `vendor/` or `node_modules/` packages never shadow it.
  
  Breaking:
  - `init` refuses an existing `callisto.toml`; the `[init]` reconcile flow is gone (an `[init]` table still loads and is ignored).
  - A non-terminal run needs `--yes --versioning`; `init --yes` alone errors.
  - `init` requires a Git repository with an `origin` remote.
  - Every command errors outside a Git repository (E058) and never searches above its root.
  - A forge repository other than `origin`'s GitHub repository is refused.
  - The written config holds only answers: no `[changesets]`, `[cascade]`, or `[init]` defaults.
  - `InitReport` JSON drops `diff` and adds `config`.
- Fix: a changeset with any unresolved package entry is no longer consumed, so its bump is not silently lost
- Text output now names registries (crates.io, npm, PyPI) and diagnostic severities in plain, lowercase words instead of internal identifiers
- Skip a private, versionless root package.json (standard npm/pnpm monorepo layout) instead of failing status/version with a missing-version error.
- callisto help <command> now prints that command's help text, including nested subcommands like callisto help pre enter
- init warns about each .changeset/config.json key it does not honour
- init rejects --forge-repository and --product-package up front when --artifact-target isn't given, instead of silently ignoring them
- An empty changeset (the shape `@changesets/cli add --empty` writes) is now accepted instead of rejected; status reports an entries-empty changeset as advisory instead of an error, and reports each unparseable changeset as a per-file error instead of aborting the whole command
- Install callisto with proto: `proto/callisto.toml` downloads the release binary for macOS arm64 and Linux x86_64 (glibc or musl). moon tasks run the installed CLI.
  
  Breaking:
  - Removed the moon extension (`callisto-moon` crate) and the `callisto-moon.wasm` release asset. Use the proto plugin and run `callisto` from moon tasks.
  - Removed the moon project-graph cross-check: `ProjectLocator::declared_edges`, `DeclaredEdge`, `DeclaredEdgeKind`, `DiagnosticCode::GraphEdgeDisagreement` and `LocateError::{MoonUnavailable, MoonOutputParse, IncompatibleMoonVersion}`. With it go `--strict-graph` on `status`, `version` and `snapshot`, `StrictFlag::StrictGraph`, and the `strict_graph` fields of `StatusOptions`/`VersionOptions`; `escalate` takes only `strict`.
  - Removed `IdentityResolver` and its errors `GraphError::UnsupportedIdentityEcosystem` (E155) and `GraphError::PackageIdentifierParse` (E156); the `callisto-cli` `wrapper` feature is gone.
- **Generated release workflows build split napi layouts**
  
  `callisto matrix` adds `manifestPath` to a napi target whose addon crate is outside the npm package's directory (e.g. `packages/napi` with the crate in `crates/binding`): the workspace `cdylib` depending on `napi` whose lib name equals `napi.binaryName`. The generated workflow passes it to `napi build --manifest-path`. No single match fails with E204, listing the candidates.
  
  The generated workflow also runs `npx --package @napi-rs/cli@3.10.4 napi ...`: the bare `npx @napi-rs/cli@3.10.4` form fails because the package has two bins.
- init's report now lists every file it wrote (or, under --dry-run, would write), including the generated workflow and .changeset/README.md
- **npm platform packages release with their owner**
  
  An `os`/`cpu` package listed in another package's `optionalDependencies` is now part of that owner: same version, no tag, pins kept in sync, published with `npm publish <dir>` before the owner. Covers napi addons and esbuild-style CLIs, including `npm/<platform>` dirs outside workspace globs. No `[[fixed-group]]` entry needed.
  
  Breaking:
  - Release intents are schema v4; re-plan intents made by older versions.
  - A dir with both `Cargo.toml` and `package.json` uses the `package.json` name as its npm release id (`npm/michi-node` → `npm/@orin-axi/michi`). Update `--package` selections and re-emit decision files.
  - Changesets must name the owner, not a platform package.
- `pre.json` and new changesets always live in the configured `[changesets] dir`, `pre exit` stages `pre.json`, and rewrites keep its line endings and indentation.
- In pre-release mode, `version` records the changesets it used in `pre.json`, so a rerun with no new changeset changes nothing instead of bumping the prerelease number and repeating changelog entries. Packages with ecosystem-qualified names (`cargo/foo`) also get correct changelog entries during a pre-release cycle.
- callisto add's interactive wizard prompts and preview now print to stderr, keeping stdout clean for scripts
- Add discoverable --help surface (8 user commands, plumbing hidden), NO_COLOR/CLICOLOR_FORCE/FORCE_COLOR-driven color and box-drawing tables for status and release --dry-run, and remove schema-version text from default output.
- **`publish-to` overrides keep `publishConfig`**
  
  A `publish-to = ["npm"]` override no longer drops `publishConfig.access` and `registry` from `package.json`, which made scoped packages publish as restricted. Explicit config still wins.
- **PyPI publish targets work in durable releases**
  
  Versions are checked via the PEP 691 JSON simple index instead of `pip`; yanked versions count as absent. Private indexes must serve the JSON simple index. Requires `curl` on the release runner.
- Package selectors (--package, add, matrix, release, config rules) now resolve consistently by any registered ecosystem-qualified or native manifest name; a mismatched-ecosystem rule or selector no longer silently matches the wrong package, and a package-set rule like `cargo/foo-*` now correctly restricts matches to Cargo packages instead of matching any ecosystem.
- **`callisto release` replaces the legacy publish commands**
  
  `callisto release` publishes, tags, and creates GitHub releases for every package whose current version has no tag, from any branch with a clean worktree. `--dry-run` previews the plan anywhere; `--package` restricts it and keeps fixed and linked group members together; an unreleased runtime, optional, or peer dependency must be selected with its dependent; `--receipt <file>` writes the receipt.
  
  Breaking:
  - Removed `callisto publish`, `plan-publish`, `tag` (including `--floating-major`), and `filter-plan`. Use `callisto release` or `callisto release --dry-run`.
  - Removed `schema --type tag` and `schema --type plan-publish`.
  - Removed graph `plan_publish`, `filter_plan_by_report`, `create_tags`, `toposort::publish_order`.
  - `release plan --package` now also keeps config-declared linked-group members, and both routes refuse an unselected unreleased dependency (`ReleaseSelectionInvalidReason::DependencyNotSelected`, was `PlatformDependencyNotSelected`).
  - Release decisions are written as schema 2 (adds `unreleasedVersion`). Schema 1 files still read; an earlier build cannot read a schema-2 decision.
- status --check and --strict now describe what they do in --help, instead of a vague placeholder
- Generated release actions install the version they're pinned to instead of always the newest release
- callisto completions and callisto schema no longer crash when piped into a command that closes its input early; they now exit cleanly.
- `init --artifact-target a,,b` (flag or interactive) errors naming the empty target instead of silently dropping it.
  The PyPI real-registry e2e test now builds offline (`--no-isolation` against the CI venv pinned setuptools/wheel); no network fetch during `python -m build`.
  `status --check` reports an ambiguous bare package name in a changeset as the `AmbiguousPackageName` diagnostic (exit 1) instead of hard-erroring.
- snapshot refreshes each ecosystem's lockfile too, so a locked install resolves right after it
- pre enter after pre exit resumes the cycle under the new tag instead of failing with a stale already-in-pre-release-mode error; pre exit with no pre.json now reports a clear fix instead of a raw I/O error
- init works without an origin remote: it writes the config and warns instead of refusing, skipping the workflow and shipping-binaries questions until origin is added
- **Faster failure on unreachable registries**
  
  Registry checks disable cargo's and npm's own retries and rely on Callisto's bounded retry. An unreachable registry now reports in seconds instead of 1–6 minutes.
- **Release artifacts are declared per package**
  
  Any targets and asset names are now accepted, not only Callisto's own four. Each artifact is recorded under the package that builds it; one whose package isn't in the release fails with E179. `--package` on one `[[fixed-group]]` member releases the whole group.
  
  Breaking: replace `[release] artifact-targets` with one block per target:
  
  ```toml
  [[release.artifact]]
  package = "cargo/my-cli"
  target = "aarch64-apple-darwin"
  asset-name = "my-cli-aarch64-apple-darwin.tar.gz"
  ```
- `callisto release` publishes a product's GitHub release only after every configured asset has uploaded, including assets built by other packages, and uploads use the product's prerelease flag. Before, such releases could publish incomplete or fail with E167.
- Release checks against crates.io, npm, PyPI, GitHub and the git remote retry on timeouts and connection failures, and a PyPI rate limit waits for `Retry-After`, instead of failing the release.
- **One release destination: `[release].forge-repository`**
  
  The forge destination moves to `forge-repository = "owner/repo"` directly under `[release]`. Each publish target uses its own registry key (`[registries.<key>]` or the built-in default). A legacy `[release.profiles.production].forge-repository` is still read when the new key is absent.
  
  Breaking:
  - `--profile` is removed from `release plan` and `release execute`.
  - `[release.profiles.<name>]` other than `production` is rejected; `registry-routes` is ignored.
  - Setting both `[release].forge-repository` and a different `[release.profiles.production].forge-repository` is rejected.
  - Release intents are schema v5 and run envelopes v3; re-plan intents made by older versions.
- **`release plan` checks what `publish` checks**
  
  Release planning now rejects an untrusted or non-https npm `publishConfig.registry`, requires an unreleased npm platform dependency to be selected with its owner, orders dev-only dependency cycles instead of failing, publishes scoped npm packages as public by default, and uses the changelog section as GitHub release notes (falling back to generated notes with a stderr notice).
  
  Breaking:
  - `--package` for a package with no pending release fails with "nothing pending to release"; one with no publish target fails with "no publish target"; a name not in the workspace is an unknown package.
  - `release plan` fails with E199 for a `publish-to` target it cannot dispatch (NuGet) instead of skipping it.
  - `callisto_graph::commands::registry_argv::npm_publish_directory_argv` takes the package name.
- The release PR action commits exactly the staged content and works when run from a subdirectory; a mismatch fails with E059.
- A release rerun adopts an existing annotated tag on the right commit even when its message differs, instead of failing depending on whether the tag had been fetched.
- **Rerunning a failed release completes it**
  
  `release execute` now adopts every effect that already landed, including a published registry version (one warning line each), and builds the receipt from in-memory execution state, so "Re-run failed jobs" finishes a partial release instead of failing with E174. Execution state is no longer persisted, and E173 and E174 are gone.
  
  Breaking:
  - `release execute --recovery` and `--state` are removed.
  - `release reconcile` and `callisto schema --type release-state` are removed.
  - The receipt's run envelope drops `kind` and is envelope schema v2.
- Output that explains why a package is released reports `release-trigger = changeset` as the default, not `auto`.
- **Release trust allows gitignored build output**
  
  A release no longer aborts because a gitignored path exists (built `.node` files, `dist/`, `node_modules/`). Modified tracked files and untracked files still block it, and the error names the path.
- Every CLI error now carries a numeric E#### code instead of a callisto::name string
- A malformed release intent file (duplicate operation, cycle, mismatched artifact roster, digest mismatch, or unsupported trust profile) reports its own specific error code from release verify and release execute, instead of one generic code for every case.
- **One build: every ecosystem and commit inference always compiled in**
  
  Commit inference now ships in the release binary. It runs only for packages with `release-trigger = "auto"`; the default `changeset` trigger is unchanged.
  
  Breaking:
  - Removed Cargo features `cargo`, `npm`, `inference` (`callisto-cli`, `callisto-graph`) and `cargo`, `npm`, `pypi`, `go`, `maven`, `nuget`, `deno` (`callisto-manifests`).
- `callisto init` now generates a release workflow for workspaces that ship `[[release.artifact]]` binaries or napi platform packages, instead of skipping them. The file is `.github/workflows/callisto-release.yml` with four jobs: `version-pr`, `plan` (`callisto release plan`), `build` (a matrix of the napi targets from `callisto matrix` plus one entry per artifact slot in the release intent) and `execute` (`napi artifacts`, then `callisto release artifact-manifest`, then `callisto release execute`). In npm workspaces, `execute` sets `NPM_CONFIG_PROVENANCE` so npm publishes carry provenance. Planning runs only when the pushed commit writes `.callisto/release-decision.json`, so ordinary pushes leave `plan`, `build` and `execute` skipped.
  
  Workspaces with maturin platform builds, or with platform packages and no `napi.targets`, still get no generated workflow. Passing `--workflow` for one of them fails with E202 and names the reason. Otherwise `init` skips the question and prints a note, which also appears in `InitReport.diagnostics` as `workflow-generation-unsupported`.
  
  `callisto matrix --format json` now lists each cargo `[[release.artifact]]` binary as a `cargo` entry in `platformTargets`, with the slot's asset name as its `artifactName`. A package that declares both platform targets and release artifacts fails with E203. A cargo `[[release.artifact]]` naming no workspace package is reported as an `unknown-package` warning instead of being dropped silently.
- The `callisto-format` and `callisto-vcs` crates are merged into `callisto-model`, and `callisto-conventional` and `callisto-changelog` into `callisto-graph`. The CLI is unchanged; library users import `callisto_model::format`, `callisto_model::vcs`, `callisto_graph::conventional` and `callisto_graph::changelog`.
- `callisto matrix` no longer collides a Cargo crate and an npm package that share a bare name (the common napi split layout).
  
  `--package` now accepts an ecosystem-qualified id (`cargo/foo`, `npm/foo`); a bare name resolves only when it names exactly one package, otherwise it errors listing the qualified candidates. A `[[release.artifact]]` binary now binds only to its own cargo package, never to a same-named package in another ecosystem.
  
  Breaking:
  - `platformTargets`/`runtimeVersions` map keys are each package's ecosystem-qualified id once a same-named package in another ecosystem exists, not always the bare name. Consumers indexing by bare name must switch to the qualified id (or keep working unchanged for any package whose name is unique in the workspace).
- callisto add --summary without --package on a non-terminal stdin now names --package as the missing flag, instead of claiming no flags were given
- **E180 for GitHub's tag-push workflow guard**
  
  When GitHub refuses a tag push from `GITHUB_TOKEN` (the tagged commit's workflows differ from every branch tip, e.g. when recovering an older release), `callisto release` reports E180 with the tag and the fix: push the tags with a PAT or deploy key, then re-run the release. Previously a generic E164.
- schema --type validate is removed and --type pre is renamed to --type pre-state (the .changeset/pre.json file shape, not pre's own report); an unrecognized --type value is now a usage error listing the supported values
- `version` checks `--strict` before writing anything, and refuses with E121 while an earlier run's changes are uncommitted and its changesets are still pending.
- `callisto status` shows real pending severity (cascade, fixed/linked groups) and folds in `validate`'s well-formedness checks under `--check`; `callisto validate` is removed.
  
  Breaking:
  - `callisto validate` is removed. Use `callisto status --check` and `callisto release --dry-run`.
  - `status --check` exits 0/1: a conventional gate on error-level diagnostics only, regardless of pending changesets. Use `status --format json`'s `.pending` (count of packages with a planned bump) to detect pending changesets.
- JSON reports (add, status, matrix, version, pre, snapshot, init, compose-pr-body) now include command and dryRun fields, and JSON error output includes command and path fields.

## 0.8.0

- **Recoverable, validated product releases**
  
  `callisto release` now recovers interrupted releases from provider observation (registry, remote tag, forge release, assets) and validates arguments and the receipt path before any effect. One profile authority governs execution (E198). `previous-tag-templates` keeps renamed tags discoverable, and the CLI product tag is now `callisto@{version}`. The `[release]` table configures product artifacts and a qualified `product-package`, with canonical destination isolation and per-command deadlines. Sources without a `[release]` plan get zero artifact slots and a notice. Registry observation goes through the ecosystem package manager, so registry resolution and authentication (including private registries) are handled by the same tool and configuration the publish uses: cargo is observed with `cargo info NAME@VERSION --registry REGISTRY` run from the workspace root, npm with `npm view`. A registry endpoint must now be `https`, with no loopback exception. PyPI publish targets are refused at plan time, because pip cannot distinguish a missing project from an unreachable index and so can never prove a version absent. A yanked crate version reads as absent (`cargo info` cannot see yanks) and the publish that follows fails closed with the typed unconfirmed-publication error rather than producing a receipt. Transient registry and forge failures (429, 5xx, rate-limited 403, timeouts, unreachable registries) are retried with bounded exponential backoff that honours `Retry-After`, instead of aborting the release. The GitHub Release is now created as a draft and published only after every product asset has been uploaded to it, so a release is never visible without its assets and an interrupted run cannot leave a published, incomplete release behind; release intents planned by an earlier version must be re-planned.

## 0.7.2

- Released together with the `workspace` fixed group.

## 0.7.1

- Released together with the `workspace` fixed group.

## 0.7.0

- **Fix three error/diagnostic messages that told the operator the wrong cause**
  
  - `callisto-vcs`: `ReleaseWorkspaceLock::acquire` reported every lock-acquisition failure -- permission denied, disk full, a filesystem that doesn't support `flock`, or any other I/O error -- as "another Callisto release already holds this workspace lock". It now distinguishes true contention (matched against `fs2::lock_contended_error()`'s `ErrorKind`, the same signal `fs2` itself uses) from other I/O failures, and reports the real underlying cause for the latter instead of misattributing it to a held lock.
  - `callisto-graph`: `IdentityResolver::resolve` collapsed both an unsupported-ecosystem case and a genuine `PackageId` parse failure into `GraphError::AmbiguousName`, which is semantically wrong for both (neither is a name-ambiguity problem) and discarded the real reason. Two new variants -- `UnsupportedIdentityEcosystem` and `PackageIdentifierParse` (carrying the underlying `PackageIdParseError`) -- now report each failure's own accurate cause.
  - `callisto-cli`: `callisto add --package name:severity` rejected an invalid severity with "Must be patch, minor, or major.", omitting `none`, which `Severity::from_str` has always accepted. The message (and the `--package` flag's help text) now lists all four accepted values.
- **Delete unused abstractions with zero real callers**
  
  Removed as pure dead-code deletions -- each had exactly one implementation (or none) reachable only through its own tests, with every real call site already going through the underlying concrete type or free function directly:
  
  - `PackageIdentityResolver` trait (`callisto-model`) -- a one-line delegate to `PackageId::matches`.
  - `ChangesetStorage` trait (`callisto-model`, re-exported from `callisto-manifests`) -- a one-line method-call spelling of the free function `atomic_write`.
  - `ManifestCstEditor` trait and its blanket impl (`callisto-manifests`) -- combined mutate-and-persist in one call, which no real caller used and which would have been the wrong shape anyway: `apply.rs` deliberately calls `write_version`/`update_dependency_spec` and `persist` as separate steps to batch several writes before one flush.
  - `ReleaseEffectAdapter` trait and `PreparedReleaseEffectAdapter` (`callisto-graph`) -- `execute_release`/`execute_release_with_artifacts` now call the prepared capability's dispatch directly instead of going through a single-implementation generic seam.
  - `RawMoonYml`/`RawMoonExtensions`/`RawMoonCallistoConfig` (`callisto-graph`) -- a config schema nothing in this crate ever deserialized a `moon.yml` file into.
  - `ReportPresenter` trait (`callisto-cli`) -- only implemented by a test-only fake built solely to exercise the trait's own default method.
  - `--skip-publish-precheck` CLI flag and `check_credentials` (`callisto-cli`) -- the flag was parsed and immediately discarded; `check_credentials` is `#[cfg(test)]`-gated and was never compiled into the production binary.
  
  No behavior change for any real caller.
- Four instances of a value being re-derived instead of reused, all fixed the same way (compute once, have both branches consume the same value):
  
  - `crates/callisto-cli/src/commands/status.rs`'s `--check` exit code recomputed `has_changesets` from `report.packages` instead of reading the field `callisto-graph`'s status command already computed and stored on `StatusReport`.
  - `crates/callisto-graph/src/commands/validate.rs`'s `--staged` and `--since` branches each ran their own `git diff`, error-mapped it, and filtered changesets identically, differing only in the git args. Factored into one `changesets_touched_by` helper.
  - `crates/callisto-graph/src/commands/tag.rs`'s floating-major tag computation (template lookup, version extract, grammar resolve, parse, render, existence check) was written out fully in both the dry-run preview branch and the write branch. Factored into `plan_floating_major`, called by both; the permit still gates only the actual `create_floating_major` call.
  - `crates/callisto-cli/src/commands/publish.rs` and `plan_publish.rs` independently wired up the identical `load_workspace` -> `plan_publish` pipeline. Factored into a shared `plan_publish::build_plan` both commands call.
- **Restructure the release PR body to group by change instead of by package, and drop redundant/misleading sections**
  
  A single `.changeset/*.md` file can name several packages, and its summary was copied verbatim into every one of them (correct and desirable for each package's own standalone `CHANGELOG.md`) -- but the PR body then rendered that same text once per package it touched, producing bodies with the same paragraphs repeated multiple times for any release spanning a fixed/linked group or a multi-package changeset. A real 10-package release PR measured at 629 lines.
  
  - `compose-pr-body`'s `### 📦 What's Changing` section (renamed from `Package Release Details`) now groups by the underlying change (a changeset file, a commit, a dependency/peer bump) and lists every package it affects in one block, instead of one full block per package. A package bumped only via a fixed/linked group with no direct change of its own is now named in a short note instead of getting an empty-looking collapsible.
  - The whole section is wrapped in one collapsible, closed by default and open only when the release contains a major bump; each change's own block follows the same rule. A routine minor/patch release now renders as just the summary table, one note, and a single closed toggle.
  - The redundant "#### Version Change" sub-heading is gone (already shown one line above in each block's `<summary>`), and the major-bump callout uses `[!WARNING]` instead of `[!IMPORTANT]`.
  - The summary table's Bump column now includes a severity emoji (🔴/🟡/🟢) for at-a-glance scanning.
  - The "Suggested PR Labels" line is removed: the label it named was never merely suggested (the release-PR script always applies it via `gh pr create --label`/`gh pr edit --add-label`), so the line was both redundant with GitHub's own label UI and factually misleading. `compose-pr-body`'s now-pointless `--label` flag is removed along with it (`ComposePrBodyArgs`/`PrBodyOptions` drop the `labels` field); the release-PR action script no longer passes `--label` to `compose-pr-body`, only to the real `gh pr create`/`gh pr edit` calls where it's actually applied.
  
  No changes to changeset authoring, parsing, or per-package `CHANGELOG.md` output -- this is scoped entirely to the PR body, the one place the same fanned-out content is read together in a single sitting.
- Two `callisto-cli` sites re-derived `PublishPlan` emptiness by hand instead of calling the canonical `PublishPlan::is_empty()` (`callisto-model`), which already ANDs all five plan fields specifically to avoid a hand-listed check silently missing one (e.g. `pypi_packages`):
  
  - `commands/publish.rs`'s `write_dry_run_text` hand-listed all five fields with `&&`.
  - `render/mod.rs`'s `render_publish` computed a `total_packages` sum of the four package-field lengths plus a separate `releases.is_empty()` check.
  
  Both now call `plan.is_empty()`. No behavior change -- `render_publish` keeps `total_packages` for its package-section-skip branch and package counts, only the true-emptiness branch now calls `is_empty()`.
- Replace `derive_release_commit_decision`'s 2*N per-manifest `git show` spawns with 2 batched `git cat-file --batch` invocations.
  
  Verifying a merged release commit's claimed version roster looped over every workspace package's canonical manifests and, for each one, called `manifest_version_at` twice -- once against the parent commit, once against the release commit -- each shelling out a separate `git show <commit>:<path>` subprocess. For a monorepo with N canonical manifests that was 2N sequential subprocess spawns to verify one release commit, on top of the `git diff-tree` call already made earlier in the same function.
  
  Since only two distinct commits are ever queried, both are now fetched with exactly one `git cat-file --batch` invocation each: every requested manifest path is written to the child's stdin up front, and each object's blob content (or `missing`, for a manifest that didn't exist yet at the parent commit) streams back on stdout in one round trip. `CommandRunner` gains a new `run_with_stdin` method (default: `Unsupported`, so none of the many existing test-double/`moon` implementors need to change) that `CliCommandRunner` implements for real, piping input on a dedicated writer thread concurrently with draining the child's stdout/stderr so a payload larger than a pipe buffer can't deadlock.
  
  Because this feeds release-commit trust verification, the batch-output parser is deliberately defensive rather than permissive: each response is matched against its exact requested `commit:path` object string (not a generic pattern), a declared content length that doesn't fit the remaining output or isn't followed by the protocol's separator byte fails the whole batch closed, and any leftover or truncated output once every requested path is accounted for is rejected rather than ignored. A new regression test drives `derive_release_commit_decision` with a recording `CommandRunner` double across three canonical manifests and asserts exactly 2 `cat-file --batch` invocations occur, not 6.
- Replace release-commit verification's changeset re-derivation with persist-and-verify. `callisto version --emit-decision <path>` now writes the exact release decision (package, target version, inclusion reason) it computed, alongside the manifest and changelog edits it already writes. `callisto release plan --from-release-commit` (now requiring a companion `--decision <path>`) verifies the merged commit's actual diff against that committed decision instead of re-deriving changeset, fixed-group, linked-group, cascade, and pre-release-policy inclusion from raw git history a second time.
  
  The prior re-derivation only understood a direct changeset-to-package match: it rejected any real release where a fixed-group cascade bumped a sibling package the deleted changeset never named, which is every release in a fixed-group workspace once more than one package versions together. Trusting the already-computed decision, tamper-checked via its own content digest, removes that entire reimplementation and the drift it was exposed to.
- `snapshot` and `tag` now share a new `abort_on_crosscheck_failures` helper (`crates/callisto-cli/src/commands/mod.rs`) instead of each hand-rolling an identical ~15-line block that cloned `ws.graph.diagnostics()`, called `callisto_graph::commands::escalate`, filtered for `Error` severity, and formatted the same abort message.
  
  **Fix**: that duplicated block called `escalate(&mut diags, true, true)` -- hardcoding both the `strict` and `strict_graph` arguments to `true` -- instead of passing through the command's actual flags, the way `status`, `validate`, and `version` already do via their `*Options` structs. In practice this meant `--strict-graph` had no CLI flag at all on `snapshot`/`tag` and no way to take effect on its own: the escalation block only ran from behind an `if args.strict` gate, so a workspace-graph-only strict check silently did nothing unless `--strict` was also passed. Both commands now accept a real `--strict-graph` flag (`SnapshotArgs`/`TagArgs` gained a `strict_graph: bool` field) and pass `args.strict`/`args.strict_graph` through to `escalate` unconditionally, matching the sibling commands' semantics: `--strict` still escalates graph diagnostics too (per `escalate`'s own `strict || strict_graph` rule), and `--strict-graph` alone now escalates them as well.
- **Parse GitHub repository and Git tag identity instead of validating ad hoc (audit pattern F)**
  
  `callisto-model` gains two real identity types replacing several independent, inconsistent ad hoc validations of the same concepts:
  
  - `GitHubRepository::parse` replaces three separate `owner/repo` checks: `GitHubAttestationPolicyV1`'s `is_safe_github_repository` (a bare `split_once('/')` with no character-class check at all), `release_pr.rs`'s `validate_repository`/`valid_repo_part` (ASCII alphanumeric plus `-_.` per part), and an entirely unvalidated `format!("{owner}/{repository}")` built from a parsed Git remote URL in `callisto-graph`. Every caller now parses through one charset rule: both `owner` and `repo` must be non-empty, ASCII alphanumeric plus `-`, `_`, `.`, and must not start or end with `-`. `GitHubAttestationPolicyV1::repository`, `GitHubArtifactAttestationV1::repository`, `ArtifactSlotId::new`'s `repository` parameter, `ReleasePrConfigV1::repository`, `ReleasePrSnapshotV2::repository`, and `ReleasePrPullRequestV2::head_repository` all change from `String` to `GitHubRepository`; it serializes and deserializes as its plain `"owner/repo"` string form (matching `ReleasePackageId`'s existing convention), so no wire-format change.
  
    **Behavior change**: this is a real tightening at a security-sensitive validation boundary (`GitHubAttestationPolicyV1` gates the `gh attestation verify --repo <value>` provenance check), not just an internal refactor. A value that previously passed `is_safe_github_repository` can now be rejected -- concretely, embedded whitespace (for example `"owner name/repo"`), a leading or trailing `-` in either part, or more than one `/`.
  
  - `TagName`'s public `String` field is now private. `TagName::parse` rejects a leading `-` (which `git`/`gh` argument parsers read as a flag, even though it is a legal Git ref character) plus anything `git check-ref-format` would reject (control characters, `..`, `@{`, a `.lock`-suffixed or leading-`.` ref component, and Git's other reserved characters). `TagName::new_unchecked` remains as a documented escape hatch for the few call sites (tag-template rendering, last-tag selection) that can prove their input is already constrained to a trusted, non-`-`-leading charset. `callisto-vcs`'s `list_tags` (both the native and shelled-out backends) now silently skips any existing repository tag ref that fails this check instead of returning it uncritically -- an existing Git ref is always legal, but not necessarily safe to hand to a CLI parser as a bare positional.
  
  `callisto-graph`'s `canonical_git_remote` now rejects a `github.com` remote whose derived owner/repository fails `GitHubRepository::parse` (as `GraphError::UnsafeGitRemote`) instead of forwarding an unvalidated string to `dispatch_forge_release`. `callisto-cli`'s `release-pr decide --repository` now rejects a leading/trailing `-` in the owner or repository name that the prior, slightly looser check accepted.
- **Render the `governed by <key> = <value> (default)` attribution line for bumps and diagnostics (§13 invariant 28)**
  
  `render::attribution::attribution_line` has existed since the config-provenance work landed but had zero callers: `render_version`'s text output printed a bump's package/from/to and a diagnostic's severity/message, but never consulted `BumpRecord.governed_by` / `Diagnostic.governed_by` at all, so an operator running `callisto version` (or `--format text` generally) had no way to see which `callisto.toml` key was responsible for a bump or warning, or whether that key was set explicitly or left at its default.
  
  `render_version` now takes the workspace's `&ResolvedConfig` and prints the attribution line under any bump or diagnostic whose `governed_by` is `Some`, via the same `attribution_line` the spec always intended to render it (`callisto-graph` computes the key, `callisto-cli` looks up and renders its current value and provenance -- neither crate re-derives the other's half). `render_diagnostics` gained a matching `Option<&ResolvedConfig>` parameter so it can do the same for any report's diagnostics; every caller other than `render_version` passes `None` today, since no other report ever populates `governed_by` on a `Diagnostic` yet, so their output is unchanged.
  
  **Signature change**: `render::render_version(report, w)` is now `render::render_version(report, cfg, w)`. `render::render_diagnostics(diagnostics, w)` is now `render::render_diagnostics(diagnostics, cfg, w)`. Both are `callisto-cli`'s own rendering functions with one production call site each (`commands/version.rs`); no other crate calls them today.
  
  Not included: `Diagnostic.governed_by` attribution for `StatusReport`, `PublishReport`, `PublishPlan`, `ValidateReport`, and `MatrixReport` is still a no-op, because none of those report kinds ever construct a diagnostic with `governed_by: Some(_)` today -- wiring it up now would mean threading `ResolvedConfig` through several more CLI command handlers for a code path with nothing to render yet. Tracked as a follow-up for whenever one of those diagnostics starts carrying a real `governed_by`, rather than done speculatively here.

## 0.6.0

- **Add `callisto filter-plan` and the primitives it's built on**
  
  New `callisto filter-plan --plan <plan> --report <report>` filters a publish plan down to what a publish report confirms actually succeeded, dropping anything that failed. Lets a release pipeline run `plan-publish` -> `publish` -> `tag`/`gh release create` as separate steps and have the last two operate on what actually shipped, instead of the pre-publish plan.
  
  Built on two new, additive primitives: `PublishPlan::is_empty()`, and `CreatedTag.isFloatingMajor` (distinguishes a floating major-version alias from an immutable per-version release tag in `callisto tag`'s output). Both are backward-compatible — no existing command's behavior changes.
- Add Callisto-owned release PR decisions with forge snapshot verification
- **Fix: credential redaction now covers the live-streamed CI log, not just the captured error**
  
  `callisto publish` streams a registry command's stderr to the terminal in real time as it runs, separately from the captured copy redacted afterward for the final error message. A credential embedded in that stderr (e.g. a private registry URL with basic auth) was previously redacted only in the captured copy -- the live stream, which a CI log persists, was not. Both are now redacted identically; the captured copy stays raw internally so error classification (rate-limit, auth-failure detection) still works on the exact upstream text.
- **Add `callisto release-pr commit-plan`**
  
  A new read-only `callisto release-pr commit-plan --base-commit <sha> --message <msg> [--out <file>]` subcommand renders a `ReleasePrCommitPlanV1` as JSON from the current Git index diff against `<sha>`. It is the building block the release action now uses to stage a release-PR update through GitHub's `createCommitOnBranch` commit API instead of a local `git push`, so the built-in `GITHUB_TOKEN` never needs `.github/workflows/*` write permission on any ref. This removes the SHA-suffixed-replacement-branch churn the prior local-push fallback caused whenever a workflow file changed on the base branch.
- **Add `--skip-publish-precheck` to skip the redundant already-published registry check**
  
  `callisto publish` previously called the registry's `is_published` check before every publish attempt, even though a fresh publish always returns false there and a conflicting publish is already correctly classified as `AlreadyPublished` from the publish call itself. Pass `--skip-publish-precheck` to skip that extra round-trip; the default behavior is unchanged.

## 0.5.0

- # Native artifact placement for CI-built platform binaries
  
  - The shipped GitHub Action (`callisto-action`) now downloads each `callisto matrix`-driven native build's CI artifact and places it into its package directory automatically before `callisto publish` runs -- closing the gap between the build matrix and a working end-to-end release for napi-rs/maturin platform packages. No consumer-authored placement step is needed; it happens whenever `nativeMatrix` is non-empty and `publish` is enabled.
  - Fixed: two packages sharing the same target platform triple no longer collapse into one `artifactName`, which previously dropped one package's build from the release silently.
  - `callisto matrix --format json`'s `artifactName` values now follow napi-rs's own `<name>-<platform>-<arch>[-<abi>]` convention (previously the raw Rust target triple), and scoped npm package names such as `@scope/addon` no longer produce an `artifactName` containing `/`, which `actions/upload-artifact` rejects.

## 0.4.1

- Released together with the `workspace` fixed group.

## 0.4.0

- **New `callisto matrix` command**
  
  - Discovers napi and maturin platform targets from `package.json`/`pyproject.toml`.
  - Builds a per-triple CI table: host runner, cross-compile flag, artifact name.
  - Reports `engines.node`/`requires-python` versions.
- **Release-pipeline / CI Action contract correctness**
  
  - **Breaking:** several `--format json` field names changed or were added (`validate`, `compose-pr-body`, `tag`, `status`, `plan-publish`) — update any scripts parsing this output.
  - Re-tagging a release that already exists no longer reports the wrong commit sha.
  - The official GitHub Action now actually opens a release PR when changesets are pending — a bug made this step unreachable before.
  - GitHub Releases are now correctly marked prerelease for PEP 440 versions too (e.g. `1.2.3a1`), not just SemVer's `-` syntax.
  - Release notes now include the real changelog section instead of nothing.
- **Security hardening across publish, git, and subprocess handling**
  
  - **Breaking:** a package name starting with `-` is now reported as its own error, instead of being misreported as a path-traversal error.
  - A malicious package name can no longer inject extra flags into the underlying `cargo publish`/`npm publish`/`pypi publish` command.
  - A malicious `publishConfig.registry` URL can no longer redirect an npm publish to an unapproved registry.
  - An absolute or `..`-containing `changesets.dir`/changelog path in `callisto.toml` is now rejected instead of allowing writes outside the workspace.
  - Credentials no longer leak into error messages from failed git or registry-CLI commands.
  - A runaway subprocess can no longer exhaust memory via unbounded output capture, or hang a command indefinitely.
  - A tag name starting with `-` is now rejected, closing a git argument-injection hole.

## 0.3.3

### Patch Changes

- # Security hardening, correctness fixes, and performance improvements
  
  ## Security
  
  - **Argument injection in publish client** (`callisto-graph`): Package names are now validated before being passed to `cargo publish`, `npm publish`, and `pypi publish`. Names beginning with `-` are rejected with an error, preventing a crafted package name from injecting flags into the subprocess.
  - **Path traversal in `changesets.dir` config** (`callisto-graph`): The `changesets.dir` value from `callisto.toml` is now validated to contain no `..` components. A value like `../../tmp` previously allowed all changeset read and write operations to escape the workspace root.
  
  ## Correctness
  
  - **Changelog idempotency on stable release after pre-release** (`callisto-changelog`): The duplicate-entry guard in `prepend()` used a substring check that incorrectly matched `## 1.0.0-alpha.1` when writing `## 1.0.0`, permanently suppressing the stable release section. Now uses an exact line-boundary match.
  - **Empty changelog section headings** (`callisto-changelog`): `### Patch Changes` (and equivalent headings) are no longer emitted when every entry in the section has a blank summary.
  - **`pre-major-inference` config field now applied** (`callisto-graph`): The per-package `pre-major-inference` setting in `callisto.toml` was parsed and stored but never consulted. `aggregate()` hardcoded `OFF` for every package. The configured policy is now applied when constructing the inference window.
  - **Inference errors now surfaced as diagnostics** (`callisto-graph`): When `SeverityInference::infer` returns an error (e.g. due to a git failure), the error was previously swallowed with no diagnostic emitted and no bump recorded. The affected package now receives a warning-level diagnostic describing the failure.
  - **Ambiguous bare package name now errors in `status`** (`callisto-graph`): In a polyglot workspace containing both `cargo/foo` and `npm/foo`, a changeset entry naming bare `foo` was silently applied to every matching package. `status()` now returns `GraphError::AmbiguousName` with the full candidate list.
  - **Version overflow returns error instead of wrapping** (`callisto-format`): Incrementing a version component equal to `u64::MAX` previously wrapped to `0` in release builds (producing a version lower than the input) and panicked in debug builds. All bump paths now use `checked_add(1)` and return `BumpError::Overflow`.
  - **Decor preserved on full-table dependency form** (`callisto-manifests`): `CargoToml::update_dependency_spec` did not clone and reapply surrounding decor when the dependency used the `[dependencies.name]` full-table form, causing trailing comments and formatting to be lost on the first version bump.
  
  ## Performance
  
  - **O(N²) package lookups eliminated in publish and version commands** (`callisto-graph`): `plan_publish` and `plan_version` called `packages().find()` inside loops over package IDs and severity entries, giving O(N²) complexity. A single `HashMap<&PackageId, &Package>` is now built once before each loop.
  - **O(N) toposort validation** (`callisto-graph`): The toposort subset-validation loop called `all_packages.contains(id)` (O(N) slice scan) per member. A `HashSet` built once before the loop reduces this to O(N) total.
  - **Eliminated intermediate allocations in graph resolver** (`callisto-graph`): `dependencies_of()` and `dependents_of()` allocated a `Vec<&DepEdge>` and immediately called `into_iter()`. Both now return the iterator directly via `flat_map`.
  - **Unique changeset slugs without clock dependency** (`callisto-cli`): `generate_human_slug` derived all three word indices from a single nanosecond timestamp, yielding at most 8,000 distinct values. Concurrent `callisto add` calls on systems with coarse clock resolution could produce the same slug, causing `atomic_write` to silently overwrite the earlier changeset. Slugs now incorporate a process-global atomic counter for guaranteed uniqueness.
  
  ## Housekeeping
  
  - Removed unreachable `calculate_bump_severity` function from `cascade.rs` that was suppressed with `#[allow(dead_code)]`.

## 0.3.2

### Patch Changes

- Release update

## 0.3.0

### Minor Changes

- Release update

## 0.2.0

### Minor Changes

- Release update

