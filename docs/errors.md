# Error codes

What each `#[diagnostic(code(...))]` in `crates/*/src` means. Every error prints its own fix (its `help` text) when it happens, so this page does not repeat it.

One registry: every diagnostic code is a numeric `E####`, across every crate (`callisto-model`, `callisto-graph`, `callisto-cli`). `callisto-cli`'s `CliError` also has variants that wrap another crate's error transparently (`#[diagnostic(transparent)]`, no `code(...)` of its own) — those are intentionally out of scope here since they have no code to document; the code you see for them at runtime is whichever code above their wrapped error already carries. The same applies to `callisto-graph`'s `GraphError::Conventional`/`GraphError::TagTemplate` and the other transparent wraps in `callisto-model` and `callisto-graph`.

Retired codes, no longer emitted and never reused: E008, E036, E042, E043, E047, E050, E053, E055, E106, E187, E195, E199, E205, E206, E216, E217, E218, E248, E253, E254, E257, E258, E262, E282, E284, E318, E339. E254 once covered every invalid `callisto.toml` value, under the name "unknown key"; an unknown key is E325, and each value condition now has its own code (E330 to E338). E318 refused `release-pr decide` in pre mode; a release PR now runs a whole pre cycle.

## callisto-model

| Code | Meaning |
| --- | --- |
| E001 | Path is absolute; `callisto-model` paths are workspace-root-relative |
| E002 | Path is not valid UTF-8; callisto serializes paths into its JSON contract |
| E003 | Path attempts to traverse outside the workspace root |
| E004 | Value is not a valid 40-character hexadecimal commit SHA |
| E005 | Manifest role is not valid for the manifest's format |
| E006 | Package has no canonical manifest; at least one is required |
| E007 | Package's canonical manifests disagree on version grammar; it has no single version of record |
| E009 | Manifest path has an unsupported format |
| E010 | Failed to read a manifest file |
| E011 | Failed to write a manifest file |
| E012 | Manifest is not valid for its declared format |
| E013 | Manifest is missing a required field |
| E014 | Manifest's declared version string is invalid |
| E015 | Manifest inherits a key from the workspace root; that key must be written on the root manifest instead |
| E016 | Manifest format is not a supported write target |
| E017 | Manifest has no dependency of the given kind and name |
| E018 | Operation is not supported for this manifest's format |
| E019 | Format-preserving write would not round-trip |
| E020 | `<program>` was not found; callisto requires it to be available |
| E021 | `<program>` reports version `<found>`, but callisto requires <required> |
| E022 | Executing `<program>` is not supported on this surface: <reason> |
| E023 | `<program>` failed: <exit status>: <end of its output> |
| E024 | Failed to run `<program>`: <message> |
| E025 | `<program>` timed out after <seconds>s |
| E026 | Commit walk failed: <message> |
| E027 | Internal invariant violated while operating on a manifest path |
| E028 | Manifest dependency has a TOML value that is neither a string nor a table; refusing to silently no-op the rewrite |
| E029 | `<raw>` is not a valid <grammar> version: <message> |
| E034 | Cannot compare a <left> version with a <right> version |
| E054 | Reference `<ref_name>` was not found |
| E141 | Release PR repository `<repository>` is invalid |
| E142 | Release PR <kind> `<branch>` is not a safe Git branch name |
| E143 | Release PR snapshot contains the same pull request number more than once |
| E144 | Release PR snapshot does not match the configured repository or base branch |
| E145 | Managed release PR #<number> comes from foreign repository `<repository>` |
| E146 | Found <count> open managed release PRs |
| E147 | Managed release branch `<branch>` has an invalid SHA suffix |
| E148 | Release PR snapshot changed after Callisto made its decision |
| E149 | Commit plan for base commit `<base_commit>` has no file changes |
| E150 | Path `<path>` has unsupported Git mode `<mode>` |
| E151 | Path `<path>` has unsupported change kind `<kind>` |
| E152 | Commit plan is <bytes> bytes, exceeding the <limit> byte limit |
| E153 | Path `<path>` may not appear in a forge commit plan |
| E154 | Pull request #<number> targets the internal staging branch |
| E155 | Unsupported release-PR wire schema version |
| E259 | Tag template contains no `{version}` placeholder |
| E260 | Tag template contains `{version}` more than once |
| E261 | Tag template contains an unknown placeholder |
| E263 | Tag template has no literal text around `{version}`; its tag glob would be `*` |
| E264 | Tag template renders a value that is not a legal Git ref name |
| E285 | Release operation is not authorized by the embedded release decision |
| E286 | Release intent repeats an artifact slot |
| E287 | Release intent artifact slot's asset is built by a package outside the release |
| E288 | Release intent's artifact upload operations don't match its artifact slots |
| E289 | Release intent operations are not in canonical order |
| E290 | Release intent repeats a release operation |
| E291 | Release intent operation's prerequisites are not in canonical order |
| E292 | Release intent operation requires an unknown prerequisite |
| E293 | Release intent operation requires itself as a prerequisite |
| E294 | Release intent operation DAG contains a cycle |
| E295 | Unsupported release intent (or nested snapshot) wire schema version |
| E296 | Release intent's input snapshot packages are not canonical |
| E297 | Release intent digest does not match its canonical content |

## callisto-model — changeset and `pre.json` formats

| Code | Meaning |
| --- | --- |
| E035 | Bump_version requires a SemVer version; `<raw>` was parsed as <grammar> |
| E037 | Bump requires a PEP 440 version; `<raw>` was parsed as <grammar> |
| E038 | Internal error computing bumped version `<raw>`: <message> |
| E039 | Version component overflow while bumping `<raw>` |
| E040 | Changeset has no `---` frontmatter delimiter |
| E041 | Frontmatter opened with `---` but was never closed with a `---` line |
| E044 | Line <line>: frontmatter is not a YAML mapping of package names to change types: <reason> |
| E045 | Package name <found> is not a non-empty string |
| E046 | Invalid change type <found> for package <name>: expected one of major, minor, patch, none (lowercase) |
| E344 | `_` is reserved for changeset metadata and must hold a YAML mapping or list |
| E056 | Cannot write changeset: entries present but summary is empty or whitespace-only |
| E057 | Entry <index> has an empty package name |
| E268 | Entry <index> name <name> cannot be written so it reads back unchanged: a changeset name cannot contain `"`, a carriage return or a line feed, be `_`, or repeat another entry |

## callisto-model — Git access

| Code | Meaning |
| --- | --- |
| E051 | Git error: <0> |
| E052 | Reference `<ref_name>` was not found |
| E059 | Staged content for `<path>` no longer matches the index (worktree bytes hash to a different blob than the staged `<expected_sha>`) |
| E265 | Release trust requires a SHA-1 Git object format; found `<found>` |
| E266 | Release trust requires a complete, non-shallow Git repository |
| E267 | Release trust requires a clean worktree; found `<path>` |
| E300 | Could not parse `git diff --raw -z` output: <detail> |
| E301 | Could not parse `git log` output into commit records: <detail> |
| E302 | Git returned an invalid commit SHA <context>: <message> |
| E303 | Could not resolve the Git repository root: <detail> |

## callisto-graph — initialization

| Code | Meaning |
| --- | --- |
| E304 | Package `<package>` produces an executable, but init cannot build binary artifacts for `<ecosystem>` |

## callisto-graph — changelog

| Code | Meaning |
| --- | --- |
| E060 | Changelog rendering requires at least one entry, but received empty input |
| E061 | Cannot render a changelog entry with `Severity::None` |
| E062 | Failed to read the changelog file |
| E063 | Failed to write the changelog file |

## callisto-graph — conventional commits

| Code | Meaning |
| --- | --- |

## callisto-graph — config (`callisto.toml`)

| Code | Meaning |
| --- | --- |
| E110 | Failed to read `callisto.toml` |
| E111 | `callisto.toml` is not valid TOML |
| E325 | `callisto.toml` sets a key Callisto does not know, including the retired `[[package-set]]` |
| E326 | `callisto.toml` has a value that does not fit its key (wrong type, or a required key missing) |
| E113 | A package's `changelog` path is absolute or contains `..`, and would escape the workspace root |
| E116 | `changesets.dir` is absolute or contains `..`, and would escape the workspace root |
| E197 | Invalid `[release]` product configuration |
| E249 | Two different groups both list the same member |
| E250 | One group lists the same member more than once |
| E251 | Group has no members |
| E252 | Duplicate group name |
| E255 | `cascade.bump-severity` is invalid |
| E256 | `pre-major-inference` is invalid |
| E330 | A `publish-to` entry in a `[[package]]` block is not a publish target |
| E331 | A `release-trigger` in a `[[package]]` block is not `changeset` or `auto` |
| E332 | `cascade.mode` is not `always` or `out-of-range` |
| E333 | `changelog.layout` is not `grouped` or `flat` |
| E334 | A `[registries.<name>]` entry has a `kind` that is not `cargo`, `npm` or `pypi`, or a predeclared registry (`crates-io`, `npm`, `pypi`) has a kind other than its own |
| E335 | A `[registries.<name>]` entry that is not `pypi` sets `publish-url` |
| E336 | A `[registries.<name>]` entry of kind `cargo` sets `url` |
| E337 | A registry's `confirm-timeout` or `publish-timeout` is not a duration from 1s to 1h |
| E338 | The `match` of a `[[package]]` block is not a valid package pattern (a `..` or leading `-` in a name, or an invalid glob), or a glob `match` sets `previous-tag-templates` |

## callisto-graph — workspace graph

| Code | Meaning |
| --- | --- |
| E030 | Workspace root not found between `<path>` and the Git repository root `<path>` |
| E031 | Failed to walk filesystem under `<path>`: <message> |
| E032 | Project path `<path>` is outside the workspace root `<root>` |
| E033 | VCS error during workspace location: <0> |
| E058 | `<path>` is not inside a Git repository |
| E209 | Failed to parse manifest `<path>`: <message> |
| E210 | A `.changeset/*.md` file failed to parse: `<path>`: <source> |
| E100 | Package ID is defined at more than one manifest path, or two paths declare names one registry treats as the same project (PyPI names equal under PEP 503, Cargo names equal under case and `-`/`_`) |
| E101 | A package's explicit `tag-template` equals another package's default tags |
| E102 | Named package was not found in the workspace. When up to three workspace packages have a similar name, a second line reads ``did you mean `cargo/lib`?`` (comparison ignores case and the ecosystem prefix). |
| E103 | A bare name matches more than one package; the message lists their qualified ids |
| E104 | Dependency cycle detected among workspace packages |
| E105 | Version cascade failed to converge after its iteration limit |
| E107 | Group's members use incompatible version grammars |
| E108 | Group lists a member not found in the workspace. A member is a package's name in that ecosystem, so a dual Cargo and npm package whose npm name is `@orin-dx/michi` is `npm/@orin-dx/michi`, not `npm/michi-node`; the message suggests the name when one package has it under another ecosystem or directory. |
| E109 | Package is listed in more than one conflicting group |
| E114 | Failed to parse `.changeset/pre.json` |
| E115 | Failed to read `.changeset/pre.json` |
| E117 | Manifest's on-disk version doesn't match the version plan's expected from/to version |
| E118 | Package declares platform targets through both `napi.targets` and `[tool.maturin].targets` |
| E119 | Package's `publish-to` target ecosystem doesn't match its detected ecosystem |
| E120 | Package's `publishConfig.registry` (npm) in package.json is not one of the approved `[registries]` entries (only the scheme and host are shown; compare the full URL) |
| E121 | A canonical manifest's on-disk or staged version differs from its version at `HEAD` while release inputs remain in `HEAD` or the working tree, or a staged version change remains outside pre mode |
| E122 | A filesystem operation failed while applying the version plan |
| E123 | Release intent references a package that is not an exact selected workspace package |
| E124 | Release intent no longer matches the current workspace snapshot |
| E125 | Cannot read a release input file |
| E126 | Registry binding is not a credential-free canonical URL |
| E127 | Release execution state is invalid |
| E132 | `origin` is missing or not a hosted Git remote |
| E136 | Artifact manifest is not authorized by this release intent |
| E137 | Artifact path is unsafe (e.g. escapes the artifact directory) |
| E138 | Cannot read a build artifact |
| E139 | Artifact doesn't match its manifest digest or byte length |
| E140 | GitHub could not verify the artifact's attestation |
| E157 | Registry reported a package version published, but still did not show it after the confirmation window. Callisto waits the registry's `confirm-timeout` (default 6 minutes for npm and PyPI, 2 for Cargo) before reporting this. After a text-mode error, the most recent failed command, its exit status and the end of its stderr and stdout (20 lines or 2 KiB each, credentials redacted) are printed. |
| E158 | Release intent could not be constructed |
| E159 | Release operation could not be constructed |
| E160 | Release decision could not be constructed |
| E161 | Release input snapshot could not be constructed |
| E162 | Release package identifier is invalid |
| E163 | Registry operation for a package failed |
| E164 | A release subprocess command failed |
| E165 | Release commit verification failed |
| E166 | Cannot decode the committed release decision file |
| E167 | Remote release state (tag, forge release, registry, or artifact) conflicts with this release intent |
| E168 | Release feature/combination is not implemented, including a registry set only in a yarn workspace's `.yarnrc.yml` or a bun workspace's `bunfig.toml`, which `npm publish <tarball>` does not read |
| E169 | Release `--package` selection is invalid. A version `callisto snapshot` wrote is never selectable. |
| E170 | Release precondition is unmet (e.g. detached HEAD, missing GitHub remote, workspace below the repository root) |
| E171 | Internal release invariant violated |
| E340 | An interrupted `version` run left a checkpoint, and `HEAD`, the tags, the Callisto version, the workspace or a file the plan was derived from or writes (a manifest, `callisto.toml`, a changeset) is neither as recorded nor as a finished run would leave it, so it cannot resume |
| E341 | Another `version` run created the checkpoint between this run's check and its own |
| E328 | `release pending --from` names a commit that is not a release commit on this branch |
| E172 | Release execution is incomplete: one or more operations lack verified terminal success |
| E175 | Configured artifact repository doesn't match the prepared GitHub push remote |
| E176 | Cannot dispatch a release operation because its provider observation is indeterminate; the message says why (an HTTP status, a failed command, an answer that could not be understood, or a timeout). After a text-mode error, the most recent failed command, its exit status and the end of its stderr and stdout (20 lines or 2 KiB each, credentials redacted) are printed. |
| E177 | Provider observation is not usable as release evidence |
| E178 | Release run envelope is not valid for this intent |
| E179 | An asset's owning package is not part of this release |
| E180 | Remote refused a tag push: a GitHub App token cannot push a commit whose `.github/workflows/` differs from every branch tip |
| E188 | No package produces a binary artifact; nothing to ship |
| E189 | `--product-package` value is invalid |
| E190 | `callisto init` target already exists; workspace is already initialized |
| E191 | Workspace root is not a Git repository |
| E278 | `callisto init` failed to write a file it needed to write |
| E193 | Package matches more than one tag naming convention |
| E194 | More than one package shares a `v{version}` tag |
| E196 | `--artifact-target` triple is invalid |
| E198 | `[release]` has no forge repository: origin is not a GitHub repository and no `forge-repository` is set |
| E200 | Generated workflow file already exists; `callisto init` refuses to overwrite it |
| E201 | Couldn't resolve `callisto@{version}` to a commit on `orin-dx/callisto` |
| E202 | `callisto init` cannot generate a release workflow for this workspace |
| E203 | Package declares platform targets and also ships `[[release.artifact]]` binaries; only one is allowed |
| E204 | napi package needs exactly one napi `cdylib` crate matching its binary name, and none or more than one candidate exists |
| E207 | Computed bump for a package would move its version backwards |
| E208 | A lockfile refresh command exited non-zero while applying the version plan |
| E245 | `pre.json` records a bare name that now names several packages, and none was the only one when `pre.json` was added |
| E246 | Version dependency edge involves incompatible version grammars |
| E247 | On-disk versions changed since the version plan was generated |
| E305 | `pre.json` records two entries for the same package (a bare or alternate key and the qualified key) with different versions |
| E306 | The Python build, `npm pack` or artifact manifest for a package did not provide the files its release publishes: no wheel or sdist, no tarball named for the version, or no sealed set while a manifest is present |
| E307 | PyPI holds a file with different bytes than the file this release is publishing: one this run uploaded, or one the build job sealed |

## callisto-cli

| Code | Meaning |
| --- | --- |
| E211 | Wraps a registry client error (message is the underlying error's own text) |
| E212 | Wraps a `.changeset/pre.json` parse error (message is the underlying error's own text) |
| E213 | An I/O error, optionally naming the path being accessed |
| E214 | Refusing to prompt interactively: prompts need a terminal on stdin and stderr and `--format text`, and `--package` was not given |
| E215 | Release intent's schema version doesn't match what this build reads |
| E219 | Release intent declares no binary artifact slots; no artifact manifest can be created |
| E220 | Artifact manifests require a Git commit release source |
| E221 | A declared artifact isn't a regular file directly in the artifact directory |
| E222 | A declared artifact resolves outside the artifact directory |
| E223 | Cannot create the artifact manifest |
| E224 | `--from-release-commit` value is not a valid merged release commit |
| E225 | `--decision` file is outside the selected `--source-root` |
| E226 | `--decision` path is invalid |
| E227 | `--package` value is not a valid ecosystem-qualified package identity |
| E228 | `--orchestration-revision` value is invalid |
| E229 | `--artifact-repository` value is invalid |
| E230 | `--artifact-repository` doesn't match an explicit `[release].forge-repository` in callisto.toml |
| E231 | Product release planning requires both `--orchestration-revision` and `--artifact-repository` |
| E232 | `--artifact-manifest`/`--artifact-dir` given, but the intent declares no artifact slots and the manifest seals no Python files |
| E233 | Intent declares artifact slots or the manifest seals Python files, but `--artifact-manifest`/`--artifact-dir` are missing |
| E234 | Release run envelope is not valid for this intent |
| E235 | Cannot issue the terminal release receipt |
| E236 | Release intent file is invalid |
| E237 | Artifact manifest file is invalid |
| E238 | A release JSON file (intent, decision, snapshot, manifest, preview) is not well-formed |
| E239 | This workspace cannot release locally |
| E240 | Refusing to prompt interactively: prompts need a terminal on stdin and stderr and `--format text`, so `init` needs flags, and required flags are missing |
| E241 | `init --yes` is missing required flag(s) |
| E242 | `--workflow` and `--no-workflow` are mutually exclusive |
| E243 | `pre enter` was run while `.changeset/pre.json`'s mode is already `pre` |
| E244 | `pre exit` was run with no `.changeset/pre.json` on disk |
| E269 | An interactive prompt (selection, confirmation, or text input) failed |
| E270 | `add --package` value is not a `name:severity` pair |
| E271 | `add --package` severity is not `none`, `patch`, `minor`, or `major` |
| E272 | `add` found no packages in the workspace to select from interactively |
| E273 | `add`'s interactive wizard ended with no packages selected |
| E274 | `add --package` was given with no `--summary` in non-interactive mode |
| E275 | `add --summary` is empty or whitespace-only |
| E276 | `version --emit-decision` or `--emit-preview` was run with `--dry-run`, but emitting the file writes it |
| E277 | `--strict` escalated one or more workspace graph diagnostics to errors |
| E279 | `pre enter` was given an empty or whitespace-only tag |
| E280 | `pre exit` was run after prerelease mode was already exited |
| E281 | A `release-pr` `--decision`/`--snapshot` argument given inline or on stdin is not valid JSON |
| E283 | `help` named a subcommand that doesn't exist |
| E298 | `init --product-package` given without `--artifact-target` |
| E299 | `init --workflow`/`--artifact-target` given without a hosted `origin` remote |
| E342 | `init` found a Changesets config that leaves `access` restricted or absent, and scoped npm packages with no `publishConfig.access` that callisto would publish as public |
| E343 | An interactive prompt was cancelled with Esc or Ctrl-C; nothing was written. The process exits 130 |
| E308 | `release build-python` or `artifact-manifest --seal-python` on an intent that publishes no Python package, `release pack-npm` or `--seal-npm` on one that publishes no npm package, or `release package-cargo` on one that publishes no crate |
| E309 | `release artifact-manifest`, `release plan`, `release execute`, `release-pr commit-plan`, `release build-python`, `release pack-npm` or `release package-cargo` was run with `--dry-run`, which it refuses |
| E310 | Failed to read manifest `<path>`: <message> |
| E311 | Invalid workspace membership in `<path>`: <message> |
| E312 | Package `<path>` is reached through a symbolic link, which Git cannot stage |
| E313 | The workspace is incomplete: N manifest(s) could not be resolved |
| E314 | Cannot apply the version plan: N file(s) cannot be written, so nothing was changed |
| E315 | Commit-based version inference needs the full Git history, but this repository is a shallow clone |
| E316 | A package reference uses the colon form (`cargo:foo`). The slash form is the only qualified spelling in `callisto.toml`, changesets, `pre.json` and command-line arguments. |
| E317 | A package named in `callisto.toml`, or in `add --package` or `matrix --package`, has no ecosystem (`foo`) or an unsupported one (`go/foo`). Those places accept no other form; changeset entries keep native names. |
| E319 | A dependency spec is out of range of the new version and cannot be rewritten mechanically (an npm range with spaces, `||`, a hyphen or a wildcard, or a Cargo range whose upper bound excludes the new version) |
| E320 | A local release would tag a version the registry already holds on a commit whose files differ from the commit that set it, or whose version commit is not in this history. The fix names the commit to check out (`git checkout --detach <sha>`); `callisto release` then adopts the published version and tags that commit. When no commit is named, check out the commit that was published, or tag it by hand. |
| E321 | A `[registries.<name>]` entry for a custom registry has no `kind` |
| E322 | A first release's version is already on the registry under a different repository, so the name belongs to another project |
| E323 | A first crates.io release of a crate with no `description`, or neither `license` nor `license-file` |
| E324 | A `snapshot --tag` is empty or has a character other than a letter, digit or `-`; a `pre enter` tag has an empty `.`-separated part or such a character |
| E327 | `release pending --from` is not a full 40-character hexadecimal commit SHA |
| E329 | `add --package` names the same package more than once (even with different severities) |
