# Error codes

Every Callisto error carries a stable numeric code (`E####`) and prints a suggested fix (`help`) when it occurs. Codes are grouped below by the workflow where you are most likely to see them.

Retired codes (never emitted and never reused): E008, E016, E036, E042, E043, E047, E050, E053, E055, E106, E187, E195, E199, E205, E206, E216, E217, E218, E234, E248, E253, E254, E257, E258, E262, E282, E284, E318, E339.

## Setup & configuration

### Workspace discovery & paths

| Code | Meaning |
| --- | --- |
| E001 | Path is absolute; workspace paths must be relative to the workspace root |
| E002 | Path is not valid UTF-8; Callisto serializes paths into its JSON contract |
| E003 | Path attempts to traverse outside the workspace root |
| E030 | Workspace root not found between `<path>` and the Git repository root `<path>` |
| E031 | Failed to walk filesystem under `<path>` |
| E032 | Project path `<path>` is outside the workspace root `<root>` |
| E033 | Git/VCS error during workspace location |
| E058 | `<path>` is not inside a Git repository |
| E310 | Failed to read manifest `<path>` |
| E311 | Invalid workspace membership in `<path>` |
| E312 | Package `<path>` is reached through a symbolic link, which Git cannot stage |
| E313 | The workspace is incomplete: one or more manifests could not be resolved |

### Manifests

| Code | Meaning |
| --- | --- |
| E005 | Manifest role is not valid for the manifest's format |
| E006 | Package has no canonical manifest; at least one is required |
| E007 | Package's canonical manifests disagree on version grammar (for example co-located Cargo and Python manifests in one directory) |
| E009 | Manifest path has an unsupported format |
| E010 | Failed to read a manifest file |
| E011 | Failed to write a manifest file |
| E012 | Manifest is not valid for its declared format |
| E013 | Manifest is missing a required field |
| E014 | Manifest's declared version string is invalid |
| E015 | Manifest inherits a key from the workspace root; that key must be written on the root manifest instead |
| E017 | Manifest has no dependency of the given kind and name |
| E018 | Operation is not supported for this manifest's format |
| E019 | Format-preserving write of a manifest would not round-trip |
| E027 | Internal invariant violated while operating on a manifest path |
| E028 | Manifest dependency has a TOML value that is neither a string nor a table; refusing to silently no-op the rewrite |
| E209 | Failed to parse manifest `<path>` |

### `callisto.toml` & package rules

| Code | Meaning |
| --- | --- |
| E110 | Failed to read `callisto.toml` |
| E111 | `callisto.toml` is not valid TOML |
| E113 | A package's `changelog` path is absolute or contains `..`, and would escape the workspace root |
| E116 | `changesets.dir` is absolute or contains `..`, and would escape the workspace root |
| E118 | Package declares platform targets through both `napi.targets` and `[tool.maturin].targets` |
| E119 | Package's `publish-to` target ecosystem does not match its detected ecosystem |
| E120 | Package's `publishConfig.registry` (npm) in `package.json` is not one of the approved `[registries]` entries (only scheme and host are shown) |
| E197 | Invalid `[release]` product configuration |
| E203 | Package declares platform targets and also ships `[[release.artifact]]` binaries; only one is allowed |
| E204 | napi package needs exactly one napi `cdylib` crate matching its binary name, and none or more than one candidate exists |
| E249 | Two different groups both list the same member |
| E250 | One group lists the same member more than once |
| E251 | Group has no members |
| E252 | Duplicate group name |
| E255 | `cascade.bump-severity` is invalid |
| E256 | `pre-major-inference` is invalid |
| E259 | Tag template contains no `{version}` placeholder |
| E260 | Tag template contains `{version}` more than once |
| E261 | Tag template contains an unknown placeholder |
| E263 | Tag template has no literal text around `{version}`; its tag glob would be `*` |
| E264 | Tag template renders a value that is not a legal Git ref name |
| E316 | A package reference uses the colon form (`cargo:foo`); use the slash form (`cargo/foo`) instead |
| E317 | A package named in `callisto.toml` or CLI flags has no ecosystem (`foo`) or an unsupported one (`go/foo`) |
| E321 | A `[registries.<name>]` entry for a custom registry has no `kind` |
| E325 | `callisto.toml` sets an unknown key, including the retired `[[package-set]]` or `cratesIo` |
| E326 | `callisto.toml` has a value that does not fit its key (wrong type, or a required key missing) |
| E330 | A `publish-to` entry in a `[[package]]` block is not a valid publish target |
| E331 | A `release-trigger` in a `[[package]]` block is not `changeset` or `auto` |
| E332 | `cascade.mode` is not `always` or `out-of-range` |
| E333 | `changelog.layout` is not `grouped` or `flat` |
| E334 | A `[registries.<name>]` entry has an invalid `kind`, or a predeclared registry (`crates-io`, `npm`, `pypi`) has a kind other than its own |
| E335 | A `[registries.<name>]` entry that is not `pypi` sets `publish-url` |
| E336 | A `[registries.<name>]` entry of kind `cargo` sets `url` |
| E337 | A registry's `confirm-timeout` or `publish-timeout` is not a duration from `1s` to `1h` |
| E338 | A `[[package]]` `match` is not a valid package pattern, or a glob `match` sets `previous-tag-templates` |

### `callisto init`

| Code | Meaning |
| --- | --- |
| E188 | No Cargo package produces a binary artifact; nothing to ship for `--artifact-target` |
| E189 | `--product-package` value is invalid |
| E190 | `callisto.toml` already exists; workspace is already initialized |
| E191 | Workspace root is not a Git repository |
| E193 | Package matches more than one tag naming convention |
| E194 | More than one package shares a `v{version}` tag |
| E196 | `--artifact-target` triple is invalid |
| E198 | `[release]` has no forge repository: `origin` is not a GitHub repository and `[release] forge-repository` is not set |
| E200 | Generated workflow file already exists; `callisto init` refuses to overwrite it |
| E201 | Could not resolve `callisto@{version}` to a commit on `orin-dx/callisto` |
| E202 | `callisto init` cannot generate a release workflow for this workspace |
| E240 | Refusing to prompt interactively (needs a TTY on stdin/stderr and `--format text`); pass `--yes` with required flags |
| E241 | `init --yes` is missing required flag(s) |
| E242 | `--workflow` and `--no-workflow` are mutually exclusive |
| E278 | `callisto init` failed to write a file |
| E298 | `init --product-package` given without `--artifact-target` |
| E299 | `init --workflow` or `--artifact-target` given without a hosted `origin` remote |
| E304 | Package produces an executable, but `init` cannot build binary artifacts for its ecosystem |
| E342 | `init` found a Changesets config leaving `access` restricted or absent, and scoped npm packages without `publishConfig.access` |

## Changesets, prereleases & versioning

### Changesets & `callisto add`

| Code | Meaning |
| --- | --- |
| E040 | Changeset has no `---` frontmatter delimiter |
| E041 | Frontmatter opened with `---` but was never closed with a `---` line |
| E044 | Frontmatter is not a YAML mapping of package names to change types |
| E045 | Package name in changeset frontmatter is not a non-empty string |
| E046 | Invalid change type for a package: expected one of `major`, `minor`, `patch`, `none` (lowercase) |
| E056 | Cannot write changeset: entries present but summary is empty or whitespace-only |
| E057 | Changeset entry has an empty package name |
| E210 | A `.changeset/*.md` file failed to parse |
| E214 | Refusing to prompt interactively (needs a TTY on stdin/stderr and `--format text`); pass `--package` and `--summary` |
| E268 | Changeset entry name cannot be serialized losslessly (contains `"`, CR/LF, is `_`, or repeats another entry) |
| E269 | Interactive prompt failed |
| E270 | `add --package` value is not a `name:severity` pair |
| E271 | `add --package` severity is not `none`, `patch`, `minor`, or `major` |
| E272 | `add` found no packages in the workspace to select from interactively |
| E273 | `add` interactive wizard ended with no packages selected |
| E274 | `add --package` was given without `--summary` in non-interactive mode |
| E275 | `add --summary` is empty or whitespace-only |
| E329 | `add --package` names the same package more than once |
| E343 | Interactive prompt was cancelled with Esc or Ctrl-C; nothing was written (exit code `130`) |
| E344 | `_` is reserved for changeset metadata and must hold a YAML mapping or list |

### Prereleases & snapshots

| Code | Meaning |
| --- | --- |
| E114 | Failed to parse `.changeset/pre.json` |
| E115 | Failed to read `.changeset/pre.json` |
| E212 | Invalid `.changeset/pre.json` JSON structure |
| E243 | `pre enter` was run while workspace is already in prerelease mode |
| E244 | `pre exit` was run with no `.changeset/pre.json` on disk |
| E245 | `pre.json` records a bare name that now matches multiple packages |
| E279 | `pre enter` was given an empty or whitespace-only tag |
| E280 | `pre exit` was run after prerelease mode was already exited |
| E305 | `pre.json` records two entries for the same package with different versions |
| E324 | `snapshot --tag` or `pre enter` tag contains invalid characters |

### Versioning, dependency graph & changelogs

| Code | Meaning |
| --- | --- |
| E029 | Version string is not valid for its grammar (SemVer or PEP 440) |
| E034 | Cannot compare versions from different grammars (SemVer vs PEP 440) |
| E035 | SemVer bump received a non-SemVer version |
| E037 | PEP 440 bump received a non-PEP 440 version |
| E038 | Internal error computing bumped version |
| E039 | Version component overflow while bumping |
| E060 | Changelog rendering received empty input |
| E061 | Cannot render a changelog entry with severity `none` |
| E062 | Failed to read a changelog file |
| E063 | Failed to write a changelog file |
| E100 | Duplicate package ID across manifests, or two paths declare names a registry normalizes to the same project |
| E101 | A package's explicit `tag-template` collides with another package's default tags |
| E102 | Named package was not found in the workspace (suggests up to three close matches when available) |
| E103 | A bare package name matches more than one package; use its qualified `ecosystem/name` ID |
| E104 | Dependency cycle detected among workspace packages |
| E105 | Version cascade failed to converge after its iteration limit |
| E107 | Group members use incompatible version grammars |
| E108 | Group lists a member not found in the workspace |
| E109 | Package is listed in more than one conflicting group |
| E117 | Manifest's on-disk version does not match the version plan's expected from/to version |
| E121 | On-disk or staged manifest version differs from `HEAD` while release inputs or staged version changes remain (interrupted `version` run) |
| E122 | Filesystem operation failed while applying the version plan |
| E207 | Computed bump for a package would move its version backwards |
| E208 | Lockfile refresh command exited non-zero while applying the version plan |
| E246 | Version dependency edge connects packages with incompatible version grammars |
| E247 | On-disk versions changed since the version plan was generated |
| E276 | `version --emit-decision` or `--emit-preview` cannot be combined with `--dry-run` |
| E277 | `--strict` escalated one or more workspace diagnostics to errors |
| E314 | Preflight check found unwritable target files before applying the version plan; nothing was changed |
| E315 | Commit-based version inference requires full Git history, but this repository is a shallow clone |
| E319 | Out-of-range dependency requirement cannot be rewritten mechanically (edit the range manually and re-run) |
| E340 | Interrupted `version` run cannot resume because recorded inputs changed since the checkpoint |
| E341 | Another `version` run created the checkpoint concurrently |

## Publishing & releasing

### Preconditions, selection & safety

| Code | Meaning |
| --- | --- |
| E126 | Registry binding URL is not a credential-free canonical HTTPS URL |
| E132 | `origin` is missing or not a hosted Git remote (`https://`, `ssh://git@`, or `git@host:owner/repo` without credentials) |
| E165 | Release commit verification failed (merged commit does not match its committed release decision, or a stale release PR merged) |
| E166 | Cannot decode the committed release decision file |
| E168 | Unsupported release feature or configuration (including a registry set only in `.yarnrc.yml` or `bunfig.toml`) |
| E169 | Release `--package` selection is invalid (duplicate, already released, missing unreleased dependency, or snapshot version) |
| E170 | Release precondition unmet (such as detached HEAD required for CI trust, workspace below repository root, or missing GitHub remote) |
| E175 | Configured artifact repository does not match the prepared GitHub push remote |
| E179 | An asset's owning package is not part of this release |
| E239 | This workspace cannot release locally (has binary artifact slots or napi platform packages); release through CI |
| E265 | Release trust requires a SHA-1 Git object format |
| E266 | Release trust requires a complete, non-shallow Git repository |
| E267 | Release trust requires a clean worktree |
| E320 | Local release would tag a published version on a commit whose package files differ from the commit that set it |
| E322 | First release version is already on the registry under a different repository |
| E323 | First crates.io release of a crate missing `description`, or both `license` and `license-file` |
| E327 | `release pending --from` is not a full 40-character hexadecimal commit SHA |
| E328 | `release pending --from` names a commit that is not a release commit on this branch |

### Registries, tools, Git & remote conflicts

| Code | Meaning |
| --- | --- |
| E020 | Required external program (`git`, `cargo`, `npm`, `twine`, `gh`, etc.) was not found on `PATH` |
| E021 | External program version is older than Callisto requires |
| E022 | Executing external program is not supported on this surface |
| E023 | External program exited non-zero |
| E024 | Failed to start external program |
| E025 | External program timed out (publish commands default to `15m`; configure `publish-timeout` under `[registries]`) |
| E026 | Git commit walk failed |
| E051 | Git command failed |
| E052 | Git reference or tag was not found |
| E054 | Model-level Git reference was not found |
| E059 | Staged content no longer matches the Git index |
| E157 | Registry reported a publish succeeded, but the version did not appear within `confirm-timeout` (default 6m for npm/PyPI, 2m for Cargo) |
| E163 | Registry operation for a package failed (authentication, rate limit, or network error) |
| E164 | Release subprocess command failed or returned unparseable output |
| E167 | Remote release state (tag, GitHub release, registry, or asset) conflicts with this release intent |
| E172 | Release execution is incomplete: one or more operations lack verified terminal success |
| E176 | Provider observation is indeterminate (network error, HTTP status, or timeout); Callisto stops without guessing |
| E180 | Remote refused tag push: `GITHUB_TOKEN` cannot push a commit whose `.github/workflows/` differs from every branch tip |
| E211 | Registry client error |
| E213 | Filesystem I/O error |
| E306 | Python build, `npm pack`, or artifact manifest did not produce the files required by the release plan |
| E307 | PyPI already holds a file under the same filename with different bytes |

## Internal & CI plumbing

These codes come from hidden CI subcommands (`release plan`, `release artifact-manifest`, `release execute`, `release-pr`), wire-format validation, or internal invariant checks.

### Release intent & artifact manifest plumbing

| Code | Meaning |
| --- | --- |
| E004 | Value is not a valid 40-character hexadecimal commit SHA |
| E123 | Release intent references a package that is not an exact selected workspace package |
| E124 | Release intent no longer matches the current workspace snapshot |
| E125 | Cannot read a release input file |
| E127 | Release execution state is invalid |
| E136 | Artifact manifest is not authorized by this release intent |
| E137 | Artifact path is unsafe (escapes the artifact directory or uses a symlink) |
| E138 | Cannot read a build artifact |
| E139 | Artifact does not match its manifest SHA-256 digest or byte length |
| E140 | GitHub could not verify the artifact's provenance attestation |
| E158 | Release intent could not be constructed |
| E159 | Release operation could not be constructed |
| E160 | Release decision could not be constructed |
| E161 | Release input snapshot could not be constructed |
| E162 | Release package identifier is invalid |
| E171 | Internal release invariant violated |
| E177 | Internal defect: release status check returned unexpected data |
| E178 | Release run envelope is not valid for this intent |
| E215 | Release intent schema version does not match this Callisto build |
| E219 | Release intent declares no binary artifact slots; no artifact manifest can be created |
| E220 | Artifact manifests require a Git commit release source |
| E221 | Declared artifact is not a regular file directly in the artifact directory |
| E222 | Declared artifact resolves outside the artifact directory |
| E223 | Cannot create artifact manifest |
| E224 | `--from-release-commit` value is not a valid merged release commit |
| E225 | `--decision` file is outside `--source-root` |
| E226 | `--decision` path is invalid |
| E227 | `--package` value is not a valid ecosystem-qualified package identity |
| E228 | `--orchestration-revision` value is invalid |
| E229 | `--artifact-repository` value is invalid |
| E230 | `--artifact-repository` does not match `[release].forge-repository` in `callisto.toml` |
| E231 | Product release planning requires both `--orchestration-revision` and `--artifact-repository` |
| E232 | `--artifact-manifest`/`--artifact-dir` given, but the intent has no binary slots and seals no Python distributions or npm tarballs |
| E233 | Intent has binary slots or seals Python distributions or npm tarballs, but `--artifact-manifest`/`--artifact-dir` are missing |
| E235 | Cannot issue terminal release receipt |
| E236 | Release intent file is invalid |
| E237 | Artifact manifest file is invalid |
| E238 | Release JSON file (intent, decision, snapshot, manifest, or preview) is not well-formed |
| E285 | Release operation is not authorized by the embedded release decision |
| E286 | Release intent repeats an artifact slot |
| E287 | Release intent artifact slot's asset is built by a package outside the release |
| E288 | Release intent artifact upload operations do not match its artifact slots |
| E289 | Release intent operations are not in canonical order |
| E290 | Release intent repeats a release operation |
| E291 | Release intent operation prerequisites are not in canonical order |
| E292 | Release intent operation requires an unknown prerequisite |
| E293 | Release intent operation requires itself as a prerequisite |
| E294 | Release intent operation DAG contains a cycle |
| E295 | Unsupported release intent (or nested snapshot) wire schema version |
| E296 | Release intent input snapshot packages are not canonical |
| E297 | Release intent digest does not match its canonical content |
| E308 | `release build-python`, `pack-npm`, `package-cargo`, or `--seal-*` called on an intent with no publishes for that ecosystem |
| E309 | CI plumbing subcommand refused `--dry-run` |

### Release-PR protocol & Git plumbing

| Code | Meaning |
| --- | --- |
| E141 | Release PR repository is invalid |
| E142 | Release PR branch is not a safe Git branch name |
| E143 | Release PR snapshot contains duplicate pull request numbers |
| E144 | Release PR snapshot does not match configured repository or base branch |
| E145 | Managed release PR comes from a foreign repository |
| E146 | Found multiple open managed release PRs |
| E147 | Managed release branch has an invalid SHA suffix |
| E148 | Release PR snapshot changed after Callisto made its decision |
| E149 | Commit plan for base commit has no file changes |
| E150 | Path in commit plan has an unsupported Git mode |
| E151 | Path in commit plan has an unsupported change kind |
| E152 | Commit plan exceeds size limit |
| E153 | Path may not appear in a forge commit plan |
| E154 | Pull request targets the internal staging branch |
| E155 | Unsupported release-PR wire schema version |
| E281 | Inline or stdin JSON argument to `release-pr` is not valid JSON |
| E283 | `help` named a subcommand that does not exist |
| E300 | Could not parse `git diff --raw -z` output |
| E301 | Could not parse `git log` output into commit records |
| E302 | Git returned an invalid commit SHA |
| E303 | Could not resolve the Git repository root |
