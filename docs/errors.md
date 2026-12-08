# Error codes

Hand-maintained from the `#[diagnostic(code(...))]` attributes in `crates/*/src`. A `callisto-model` test fails when a numeric code is missing here; a `callisto-graph` architecture test fails when an error variant carries neither a code nor `#[diagnostic(transparent)]`, or when a `callisto::`-style code survives anywhere in the workspace.

One registry: every diagnostic code is a numeric `E####`, across every crate (`callisto-model`, `callisto-graph`, `callisto-cli`). `callisto-cli`'s `CliError` also has variants that wrap another crate's error transparently (`#[diagnostic(transparent)]`, no `code(...)` of its own) — those are intentionally out of scope here since they have no code to document; the code you see for them at runtime is whichever code above their wrapped error already carries. The same applies to `callisto-graph`'s `GraphError::Conventional`/`GraphError::TagTemplate` and the other transparent wraps in `callisto-model` and `callisto-graph`.

"Fix" is the code's `help(...)` text verbatim. "—" means the variant has no help text in the source.

Retired codes, no longer emitted and never reused: E008, E050, E187, E195, E199, E216, E217, E218, E248, E253, E254, E257, E258, E282, E318, E339. E254 once covered every invalid `callisto.toml` value, under the name "unknown key"; an unknown key is E325, and each value condition now has its own code (E330 to E338). E318 refused `release-pr decide` in pre mode; a release PR now runs a whole pre cycle.

## callisto-model

| Code | Meaning | Fix |
| --- | --- | --- |
| E001 | Path is absolute; `callisto-model` paths are workspace-root-relative | Use a relative path relative to the workspace root. |
| E002 | Path is not valid UTF-8; callisto serializes paths into its JSON contract | Ensure all workspace file paths contain valid UTF-8 characters. |
| E003 | Path attempts to traverse outside the workspace root | Keep workspace file paths strictly within the workspace directory. |
| E004 | Value is not a valid 40-character hexadecimal commit SHA | Provide a valid full 40-character commit SHA. |
| E005 | Manifest role is not valid for the manifest's format | — |
| E006 | Package has no canonical manifest; at least one is required | Add a canonical manifest file for the package. |
| E007 | Package's canonical manifests disagree on version grammar; it has no single version of record | Put the Python package in its own directory; a Cargo or npm package cannot share one with it. |
| E009 | Manifest path has an unsupported format | — |
| E010 | Failed to read a manifest file | Check file permissions and path validity. |
| E011 | Failed to write a manifest file | Check write permissions on target directory. |
| E012 | Manifest is not valid for its declared format | Verify manifest syntax formatting. |
| E013 | Manifest is missing a required field | Add a `<field>` field to `<path>`, or exclude it from workspace discovery. |
| E014 | Manifest's declared version string is invalid | Fix version string to follow valid semver or ecosystem grammar. |
| E015 | Manifest inherits a key from the workspace root; that key must be written on the root manifest instead | Update workspace inheritance key in root manifest. |
| E016 | Manifest format is not a supported write target | — |
| E017 | Manifest has no dependency of the given kind and name | — |
| E018 | Operation is not supported for this manifest's format | — |
| E019 | Format-preserving write would not round-trip | Ensure CST document retains formatting structure. |
| E020 | `<program>` was not found; callisto requires it to be available | Ensure program is installed and available on system PATH. |
| E021 | `<program>` reports version `<found>`, but callisto requires <required> | Upgrade program to meet version requirement. |
| E022 | Executing `<program>` is not supported on this surface: <reason> | Run this command on a surface where `<program>` can be executed. |
| E023 | `<program>` failed: <exit status>: <end of its output> | Inspect the reported output to diagnose why `<program>` failed. |
| E024 | Failed to run `<program>`: <message> | Check that `<program>` is installed and executable, then retry. |
| E025 | `<program>` timed out after <seconds>s | The process did not exit within the allowed time. This usually indicates a network stall or a registry that is unreachable. A publish command is stopped after 15 minutes unless the registry sets `publish-timeout` in callisto.toml. |
| E026 | Commit walk failed: <message> | Inspect the reported backend failure; no more specific fix is known. |
| E027 | Internal invariant violated while operating on a manifest path | — |
| E028 | Manifest dependency has a TOML value that is neither a string nor a table; refusing to silently no-op the rewrite | Fix the dependency's TOML shape to a plain string or a table before running callisto again. |
| E029 | `<raw>` is not a valid <grammar> version: <message> | Ensure the version string strictly adheres to the <grammar> specification. |
| E034 | Cannot compare a <left> version with a <right> version | All version comparisons in a cascade step must share the same version grammar. |
| E054 | Reference `<ref_name>` was not found | Check if the reference or tag exists in local or remote Git refs. |
| E141 | Release PR repository `<repository>` is invalid | Use the exact GitHub owner/repository identity, for example `orin-dx/callisto`. |
| E142 | Release PR <kind> `<branch>` is not a safe Git branch name | Use a non-empty Git ref name without whitespace, control characters, `..`, `@{`, or shell-sensitive prefixes. |
| E143 | Release PR snapshot contains the same pull request number more than once | Refresh the forge snapshot and pass each open pull request exactly once. |
| E144 | Release PR snapshot does not match the configured repository or base branch | Collect the snapshot for the configured repository and base branch immediately before calling Callisto. |
| E145 | Managed release PR #<number> comes from foreign repository `<repository>` | Do not treat a fork branch as Callisto-managed; close or rename the lookalike before retrying. |
| E146 | Found <count> open managed release PRs | Resolve the ambiguous managed PRs manually before running the release action again. |
| E147 | Managed release branch `<branch>` has an invalid SHA suffix | Use the canonical branch or the canonical branch followed by `--` and one lowercase forty-hex commit SHA. |
| E148 | Release PR snapshot changed after Callisto made its decision | Re-run `callisto release-pr decide` with a fresh snapshot; no forge mutation was made. |
| E149 | Commit plan for base commit `<base_commit>` has no file changes | An empty commit plan means nothing was staged; check the version command actually ran. |
| E150 | Path `<path>` has unsupported Git mode `<mode>` | The forge commit API can only create plain, non-executable regular files; commit an executable bit, symlink, or submodule change through a privileged token instead. |
| E151 | Path `<path>` has unsupported change kind `<kind>` | Renames, copies, type changes, and unmerged paths cannot be expressed as forge commit additions/deletions; stage a plain add/modify/delete instead. |
| E152 | Commit plan is <bytes> bytes, exceeding the <limit> byte limit | Split the release into smaller changesets, or reduce large generated files (for example a monolithic CHANGELOG) before retrying. |
| E153 | Path `<path>` may not appear in a forge commit plan | The executor never writes `.github/workflows/*`, `.git/*`, or unsafe paths through the forge commit API; those are inherited unchanged from the base commit. |
| E154 | Pull request #<number> targets the internal staging branch | The `<release-branch>--staging` branch is reserved for the executor's own commit staging; close or rename a pull request opened against it before retrying. |
| E155 | Unsupported release-PR wire schema version | write this file again with this build: the release-PR action writes the snapshot and config, and `callisto release-pr decide` the decision; a build reads only the release files it writes |
| E259 | Tag template contains no `{version}` placeholder | Add a `{version}` placeholder to the tag template. |
| E260 | Tag template contains `{version}` more than once | Use exactly one `{version}` placeholder in the tag template. |
| E261 | Tag template contains an unknown placeholder | Remove the unknown placeholder; `{version}` is the only placeholder supported. |
| E262 | Tag template contains a glob metacharacter outside the `{version}` placeholder | Remove the glob metacharacter from the template's literal text. |
| E263 | Tag template has no literal text around `{version}`; its tag glob would be `*` | Add literal text before or after `{version}` so the tag glob is not `*`. |
| E264 | Tag template renders a value that is not a legal Git ref name | Change the tag template so its rendered form is a legal Git ref name. |
| E284 | Durable release intent uses a trust profile other than a clean Git commit | build the intent from a clean Git commit source with the GitCommit trust profile |
| E285 | Release operation is not authorized by the embedded release decision | only include operations for packages present in the release decision |
| E286 | Release intent repeats an artifact slot | list each artifact slot at most once |
| E287 | Release intent artifact slot's asset is built by a package outside the release | release the asset's package too, or put it in the product's [[fixed-group]] |
| E288 | Release intent's artifact upload operations don't match its artifact slots | make each artifact slot correspond to exactly one artifact upload operation |
| E289 | Release intent operations are not in canonical order | re-derive the intent instead of hand-editing operation order |
| E290 | Release intent repeats a release operation | list each release operation at most once |
| E291 | Release intent operation's prerequisites are not in canonical order | re-derive the intent instead of hand-editing prerequisite order |
| E292 | Release intent operation requires an unknown prerequisite | only reference prerequisites that are also in the intent's operation list |
| E293 | Release intent operation requires itself as a prerequisite | remove the operation from its own prerequisite list |
| E294 | Release intent operation DAG contains a cycle | break the prerequisite cycle among release operations |
| E295 | Unsupported release intent (or nested snapshot) wire schema version | re-run `callisto release plan` with this build to write the intent again; a build reads only the release files it writes |
| E296 | Release intent's input snapshot packages are not canonical | re-derive the intent instead of hand-editing package order |
| E297 | Release intent digest does not match its canonical content | re-derive the intent instead of hand-editing its fields |

## callisto-model — changeset and `pre.json` formats

| Code | Meaning | Fix |
| --- | --- | --- |
| E035 | Bump_version requires a SemVer version; `<raw>` was parsed as <grammar> | — |
| E036 | No versioning implementation exists for <grammar> | — |
| E037 | Bump requires a PEP 440 version; `<raw>` was parsed as <grammar> | — |
| E038 | Internal error computing bumped version `<raw>`: <message> | — |
| E039 | Version component overflow while bumping `<raw>` | — |
| E040 | Changeset does not start with a `---` frontmatter delimiter on line 1 | Add a `---` frontmatter delimiter on line 1 of the changeset file. |
| E041 | Frontmatter opened with `---` on line 1 but was never closed with a matching `---` | Ensure frontmatter block closes with `---`. |
| E042 | Line <line>: quoted name is never closed with a matching `"` | — |
| E043 | Line <line>: quoted name `<raw>` is followed by unexpected content before the `:` separator | — |
| E044 | Line <line>: no `:` separator found in <raw> | — |
| E045 | Line <line>: package name is empty | — |
| E046 | Line <line>: invalid severity for package <name>: <source> | — |
| E047 | Line <line>: package <name> is named more than once in this changeset's frontmatter (first on line <first_line>) | — |
| E344 | Line <line>: `_` is reserved for changeset metadata and must hold a YAML mapping or list | Write metadata as a valid YAML mapping or list under `_:`; no package can be named `_`. |
| E055 | Changeset has entries but an empty or whitespace-only summary | Add a non-empty summary after the closing `---` delimiter. |
| E056 | Cannot write changeset: entries present but summary is empty or whitespace-only | Provide a non-empty summary describing the change. |
| E057 | Entry <index> has an empty package name | — |
| E268 | Entry <index> name <name> cannot be written so it reads back unchanged: a changeset name cannot contain `"`, a carriage return or a line feed, be `_`, or repeat another entry | Rename the package so its name has no `"`, carriage return or line feed and is not `_`, and name each package once. |

## callisto-model — Git access

| Code | Meaning | Fix |
| --- | --- | --- |
| E051 | Git error: <0> | Inspect the reported Git failure and its context; no more specific fix is known. |
| E052 | Reference `<ref_name>` was not found | Check if reference or tag exists in local or remote Git refs. |
| E053 | Tag glob pattern `<pattern>` is not a valid glob: <message> | Fix the glob syntax (e.g. balance `{`/`}` and `[`/`]`) or use a literal tag name. |
| E059 | Staged content for `<path>` no longer matches the index (worktree bytes hash to a different blob than the staged `<expected_sha>`) | Re-stage the file with `git add` so the worktree matches the index, or read it again after staging. |
| E265 | Release trust requires a SHA-1 Git object format; found `<found>` | Run release trust checks against a repository using the SHA-1 object format. |
| E266 | Release trust requires a complete, non-shallow Git repository | Fetch full history with `git fetch --unshallow` before retrying. |
| E267 | Release trust requires a clean worktree; found `<path>` | Commit, stash, or remove the listed tracked or untracked change before retrying. |
| E300 | Could not parse `git diff --raw -z` output: <detail> | Retry; a `git diff` invocation returning output in this shape suggests a Git version mismatch. |
| E301 | Could not parse `git log` output into commit records: <detail> | Retry; a `git log` invocation returning output in this shape suggests a Git version mismatch. |
| E302 | Git returned an invalid commit SHA <context>: <message> | Retry; Git returning a commit reference in this shape suggests a Git version mismatch. |
| E303 | Could not resolve the Git repository root: <detail> | Ensure the repository's toplevel directory exists and is readable. |

## callisto-graph — initialization

| Code | Meaning | Fix |
| --- | --- | --- |
| E304 | Package `<package>` produces an executable, but init cannot build binary artifacts for `<ecosystem>` | Use `--no-workflow` for a registry-only release, or select a Cargo package with a supported binary target for `--artifact-target`. |

## callisto-graph — changelog

| Code | Meaning | Fix |
| --- | --- | --- |
| E060 | Changelog rendering requires at least one entry, but received empty input | — |
| E061 | Cannot render a changelog entry with `Severity::None` | — |
| E062 | Failed to read the changelog file | — |
| E063 | Failed to write the changelog file | — |

## callisto-graph — conventional commits

| Code | Meaning | Fix |
| --- | --- | --- |

## callisto-graph — config (`callisto.toml`)

| Code | Meaning | Fix |
| --- | --- | --- |
| E110 | Failed to read `callisto.toml` | Check that `<path>` exists and is readable. |
| E111 | `callisto.toml` is not valid TOML | Fix the TOML syntax error at the reported line in callisto.toml. |
| E325 | `callisto.toml` sets a key Callisto does not know, including the retired `[[package-set]]` | Remove or correct the key named in the message; see docs/config.md for the supported keys. Rename `[[package-set]]` to `[[package]]`. |
| E326 | `callisto.toml` has a value that does not fit its key (wrong type, or a required key missing) | Give the key a value of the type the message names, or add the missing key; see docs/config.md. |
| E113 | A package's `changelog` path is absolute or contains `..`, and would escape the workspace root | Use a forward-slash-separated path relative to the package root that does not contain '..' components. |
| E116 | `changesets.dir` is absolute or contains `..`, and would escape the workspace root | Use a forward-slash-separated path relative to the workspace root that is not absolute and does not contain '..' components. |
| E197 | Invalid `[release]` product configuration | Configure one supported product package and its artifact targets. |
| E249 | Two different groups both list the same member | List the member in only one group; remove it from all but one. |
| E250 | One group lists the same member more than once | Remove the duplicate member from the group's member list. |
| E251 | Group has no members | Add at least one member to the group, or remove the group. |
| E252 | Duplicate group name | Rename one of the two groups sharing this name. |
| E255 | `cascade.bump-severity` is invalid | Set `cascade.bump-severity` to `patch` or `minor` in callisto.toml. |
| E256 | `pre-major-inference` is invalid | Set `pre-major-inference` to `off`, `conservative`, or `conservative-feat` in callisto.toml. |
| E330 | A `publish-to` entry in a `[[package]]` block is not a publish target | Set `<location>` to a list of `crates-io`, `npm`, `pypi`, `github-release`, `none` or the name of a `kind = "cargo"` registry in `[registries]`, in callisto.toml. |
| E331 | A `release-trigger` in a `[[package]]` block is not `changeset` or `auto` | Set `<location>` to `changeset` or `auto` in callisto.toml. |
| E332 | `cascade.mode` is not `always` or `out-of-range` | Set `cascade.mode` to `always` or `out-of-range` in callisto.toml. |
| E333 | `changelog.layout` is not `grouped` or `flat` | Set `changelog.layout` to `grouped` or `flat` in callisto.toml. |
| E334 | A `[registries.<name>]` entry has a `kind` that is not `cargo`, `npm` or `pypi`, or a predeclared registry (`crates-io`, `npm`, `pypi`) has a kind other than its own | Set `kind` on `[registries.<registry>]` to the expected kind in callisto.toml. `crates-io`, `npm` and `pypi` are predeclared with their own kind: name a custom registry something else. |
| E335 | A `[registries.<name>]` entry that is not `pypi` sets `publish-url` | Remove `publish-url` from `[registries.<registry>]`, or set `kind = "pypi"`. Only a `pypi` registry has a separate upload route. |
| E336 | A `[registries.<name>]` entry of kind `cargo` sets `url` | Remove `url` from `[registries.<registry>]`; cargo takes its destination from `.cargo/config.toml`. |
| E337 | A registry's `confirm-timeout` or `publish-timeout` is not a duration from 1s to 1h | Set `<field>` to a whole number followed by `s`, `m` or `h`, from `1s` to `1h`, such as `"90s"` or `"15m"`. |
| E338 | The `match` of a `[[package]]` block is not a valid package pattern (a `..` or leading `-` in a name, or an invalid glob), or a glob `match` sets `previous-tag-templates` | Fix `<location>` in callisto.toml; see docs/config.md for the supported forms. |

## callisto-graph — workspace graph

| Code | Meaning | Fix |
| --- | --- | --- |
| E030 | Workspace root not found between `<path>` and the Git repository root `<path>` | Callisto never searches above the Git repository root. Run `callisto init` there, or add a callisto.toml, a workspace manifest (Cargo.toml with [workspace], package.json with a workspaces field, pnpm-workspace.yaml, or a .moon directory) or a package manifest (Cargo.toml with [package], package.json, or pyproject.toml) inside the repository. |
| E031 | Failed to walk filesystem under `<path>`: <message> | — |
| E032 | Project path `<path>` is outside the workspace root `<root>` | — |
| E033 | VCS error during workspace location: <0> | — |
| E058 | `<path>` is not inside a Git repository | Callisto needs a Git repository: run `git init` in the workspace root. |
| E209 | Failed to parse manifest `<path>`: <message> | Fix the manifest's syntax; a workspace member's manifest is never skipped. |
| E210 | A `.changeset/*.md` file failed to parse: `<path>`: <source> | Fix the changeset file's frontmatter, or delete it and write a new one. |
| E100 | Package ID is defined at more than one manifest path, or two paths declare names one registry treats as the same project (PyPI names equal under PEP 503, Cargo names equal under case and `-`/`_`) | Rename one package so its name is unique across the workspace. |
| E101 | A package's explicit `tag-template` equals another package's default tags | Change that `tag-template`, or remove it so the package uses its default. |
| E102 | Named package was not found in the workspace. When up to three workspace packages have a similar name, a second line reads ``did you mean `cargo/lib`?`` (comparison ignores case and the ecosystem prefix). | Check the package's name and ecosystem, or that its directory has a manifest callisto discovers.<hint> |
| E103 | A bare name matches more than one package; the message lists their qualified ids | Write the qualified id instead of `<name>`, e.g. in a changeset `cargo/<name>: minor`. |
| E104 | Dependency cycle detected among workspace packages | Refactor workspace dependencies to break the cyclic dependency chain. |
| E105 | Version cascade failed to converge after its iteration limit | Check for oscillating peer or linked group dependencies. |
| E106 | Fixed group's members have divergent on-disk versions | Align on-disk versions for all members of the fixed group. |
| E107 | Group's members use incompatible version grammars | Use the same version grammar for every member of the group. |
| E108 | Group lists a member not found in the workspace. A member is a package's name in that ecosystem, so a dual Cargo and npm package whose npm name is `@orin-dx/michi` is `npm/@orin-dx/michi`, not `npm/michi-node`; the message suggests the name when one package has it under another ecosystem or directory. | Remove the member from the group, or add its manifest to the workspace.<hint> |
| E109 | Package is listed in more than one conflicting group | List the package in only one fixed or linked group. |
| E114 | Failed to parse `.changeset/pre.json` | Restore .changeset/pre.json from Git or correct it. Callisto reads the shape @changesets/cli 2.x writes (`mode`, `tag`, `initialVersions`, `changesets`) and the one 3.x writes (`mode`, `tag`). |
| E115 | Failed to read `.changeset/pre.json` | Check that the file named above is readable. |
| E117 | Manifest's on-disk version doesn't match the version plan's expected from/to version | The manifest version does not match the plan's from or to version. This may indicate the manifest was modified outside of callisto after the plan was generated. |
| E118 | Package declares platform targets through both `napi.targets` and `[tool.maturin].targets` | Remove one of the two target declarations -- either napi.targets in package.json or [tool.maturin].targets in pyproject.toml -- from the package's manifest. |
| E119 | Package's `publish-to` target ecosystem doesn't match its detected ecosystem | Remove the mismatched target from publish-to, or fix the [[package]] rule so it only matches packages in that ecosystem. |
| E120 | Package's `publishConfig.registry` (npm) in package.json is not one of the approved `[registries]` entries (only the scheme and host are shown; compare the full URL) | `publishConfig.registry` in package.json is manifest-controlled data (a PR author can set it in their own package.json), not operator config, so it is never trusted verbatim as a publish destination. The URL must use the `https` scheme and must exactly match a `url` configured on an `npm`-kind entry in `[registries]` in callisto.toml. Add the registry there if it is a legitimate private registry, or remove the override from package.json. |
| E121 | A canonical manifest's on-disk or staged version differs from its version at `HEAD` while release inputs remain in `HEAD` or the working tree, or a staged version change remains outside pre mode | Inspect the manifest and release inputs in both `git diff` and `git diff --cached`. If these are correct outputs from an interrupted run, finish removing its retained changeset or pre-state input with `git rm -- <path>` and commit the result. Otherwise, commit the intended version changes or restore the affected files to HEAD before running `version` again. |
| E122 | A filesystem operation failed while applying the version plan | Check file permissions and that the path still exists, then re-run `callisto version`. |
| E123 | Release intent references a package that is not an exact selected workspace package | Rebuild the release intent from the current workspace instead of reusing a selection from another workspace. |
| E124 | Release intent no longer matches the current workspace snapshot | Regenerate and reapprove the release intent; no release operation was authorized. |
| E125 | Cannot read a release input file | Ensure the release manifest and configuration files remain readable until validation completes. |
| E126 | Registry binding is not a credential-free canonical URL | Use a URL without userinfo, query parameters, or fragments in callisto.toml. |
| E127 | Release execution state is invalid | Regenerate the release intent; no release operation was authorized. |
| E132 | `origin` is missing or not a hosted Git remote | Missing: add it with `git remote add origin <url>`. Not hosted: use an https:// or ssh://git@ URL, or git@host:owner/repo, without credentials; inspect with `git remote get-url --push --all origin`, fix with `git remote set-url --push origin <url>`. |
| E136 | Artifact manifest is not authorized by this release intent | Re-run `callisto release artifact-manifest` for this exact release intent; no artifact was uploaded. |
| E137 | Artifact path is unsafe (e.g. escapes the artifact directory) | Place the built asset directly beneath the explicit artifact directory without symbolic links. |
| E138 | Cannot read a build artifact | Ensure the build artifact is readable and has not changed since it was attested. |
| E139 | Artifact doesn't match its manifest digest or byte length | Rebuild and re-attest the artifact; it was not uploaded. |
| E140 | GitHub could not verify the artifact's attestation | Verify that the artifact was built by the exact trusted workflow and source commit declared in the release intent. |
| E157 | Registry reported a package version published, but still did not show it after the confirmation window. Callisto waits the registry's `confirm-timeout` (default 6 minutes for npm and PyPI, 2 for Cargo) before reporting this. After a text-mode error, the most recent failed command, its exit status and the end of its stderr and stdout (20 lines or 2 KiB each, credentials redacted) are printed. | The publish command already ran and the registry client reported success; this is registry propagation lag, not an unauthorized or stale operation. Re-run the failed job once the registry shows the version -- do not regenerate the release intent. To wait longer, set `confirm-timeout` on the registry in callisto.toml. |
| E158 | Release intent could not be constructed | Fix the reported release-intent construction problem (for example, an unsupported execution trust profile) and rebuild the release intent from a valid decision. |
| E159 | Release operation could not be constructed | Fix the reported release-operation construction problem in the source release decision or package graph. |
| E160 | Release decision could not be constructed | Fix the reported release-decision problem (for example an empty or duplicate roster) and re-derive it. |
| E161 | Release input snapshot could not be constructed | Fix the reported release-input-snapshot problem (for example a duplicated package) and re-derive it. |
| E162 | Release package identifier is invalid | Correct the malformed release package identifier reported here; it must be an exact ecosystem/name pair. |
| E163 | Registry operation for a package failed | The registry itself rejected or could not complete the operation (authentication, rate limiting, or a network failure). Resolve the underlying registry condition and retry; this is not a stale or unauthorized release intent. |
| E164 | A release subprocess command failed | Inspect the reported program, arguments, and output to diagnose why the release subprocess failed or produced output that could not be parsed. |
| E165 | Release commit verification failed | The committed release decision, changelog, or manifest diff does not match what this commit claims to release. Reconcile the commit's contents with its release decision instead of regenerating the intent. If a stale release PR merged without deleting the changesets it recorded, revert its release payload; see 'A stale release PR' in docs/releasing.md. |
| E166 | Cannot decode the committed release decision file | Re-run the release-PR workflow with this build so it writes the release PR's decision again; a build reads only the decision it writes, and this one was not treated as authorizing a release. Release a commit an older build merged with that build. |
| E167 | Remote release state (tag, forge release, registry, or artifact) conflicts with this release intent | Either remote state differs from this release intent, or an effect this run made was not visible within a minute. Re-run to adopt a completed effect; if the conflict remains, reconcile the remote state by hand -- this intent's authorization is not in question. |
| E168 | Release feature/combination is not implemented, including a registry set only in a yarn workspace's `.yarnrc.yml` or a bun workspace's `bunfig.toml`, which `npm publish <tarball>` does not read | This combination is not implemented for release; adjust the release configuration to use a supported combination. A registry set in `.yarnrc.yml` or `bunfig.toml` is not read by `npm publish <tarball>`: move it to `publishConfig.registry` in package.json or to `.npmrc`. |
| E169 | Release `--package` selection is invalid. A version `callisto snapshot` wrote is never selectable. | Select each package at most once, only packages with a pending release and a publish target, and every unreleased platform package a selected npm package depends on. |
| E170 | Release precondition is unmet (e.g. detached HEAD, missing GitHub remote, workspace below the repository root) | Satisfy the reported precondition (for example a detached HEAD or a configured GitHub remote) before retrying. |
| E171 | Internal release invariant violated | This is an internal callisto defect, not an operator action; report it along with the full error detail. |
| E340 | An interrupted `version` run left a checkpoint, and `HEAD`, the tags, the Callisto version, the workspace or a file the plan was derived from or writes (a manifest, `callisto.toml`, a changeset) is neither as recorded nor as a finished run would leave it, so it cannot resume | Run `callisto version` again only with the inputs it started from. To give up on the interrupted run, delete its checkpoint with `git update-ref -d refs/worktree/callisto/checkpoint/version`, then follow the E121 steps to finish or undo what it wrote. |
| E341 | Another `version` run created the checkpoint between this run's check and its own | Wait for the other run to finish, then run `callisto version` again to resume or finish its work. |
| E328 | `release pending --from` names a commit that is not a release commit on this branch | Pass a release commit from `callisto release pending` run without `--from`, on this branch's first-parent history. |
| E172 | Release execution is incomplete: one or more operations lack verified terminal success | Rerun the release: it adopts every operation that already landed and retries the rest. Do not treat this release as successful. |
| E175 | Configured artifact repository doesn't match the prepared GitHub push remote | Use the repository derived from the trusted Git remote; Callisto will not upload product assets to a caller-selected repository. |
| E176 | Cannot dispatch a release operation because its provider observation is indeterminate; the message says why (an HTTP status, a failed command, an answer that could not be understood, or a timeout). After a text-mode error, the most recent failed command, its exit status and the end of its stderr and stdout (20 lines or 2 KiB each, credentials redacted) are printed. | Restore provider credentials or connectivity, then retry. Callisto will not dispatch an effect while it cannot determine the remote identity. |
| E177 | Provider observation is not usable as release evidence | This is an internal callisto defect: a provider adapter produced evidence that does not belong to the operation's role. Report it with the full error detail. |
| E178 | Release run envelope is not valid for this intent | Re-plan the release intent, or run execute with the orchestration revision and artifact manifest the intent was planned against. |
| E179 | An asset's owning package is not part of this release | Release `<package>` in the same run: add a changeset for it, or put it in the product's [[fixed-group]]. |
| E180 | Remote refused a tag push: a GitHub App token cannot push a commit whose `.github/workflows/` differs from every branch tip | This happens when releasing a commit that is not a branch tip (for example, recovering an older release) with GITHUB_TOKEN, which cannot be granted the `workflows` scope. Push tag `<tag>`, and every other tag of this release, as an annotated tag at <target> with a non-App credential (a PAT or deploy key), then re-run the release. |
| E188 | No package produces a binary artifact; nothing to ship | Remove --artifact-target, or add a binary target ([[bin]], an npm `bin`, or [project.scripts]). |
| E189 | `--product-package` value is invalid | Name one of the binary-producing packages: <candidates>. |
| E190 | `callisto init` target already exists; workspace is already initialized | Edit callisto.toml directly; `callisto init` only scaffolds a workspace without one. `callisto init --workflow` adds the release workflow to an initialized workspace. |
| E191 | Workspace root is not a Git repository | Run `git init` in the workspace root, then re-run `callisto init`. |
| E278 | `callisto init` failed to write a file it needed to write | Check file permissions and that the path still exists, then re-run `callisto init` (or `callisto init --workflow` if `callisto.toml` was already written). |
| E193 | Package matches more than one tag naming convention | Write a [[package]] entry for it with `tag-template` set to the current convention and `previous-tag-templates` listing the older ones. |
| E194 | More than one package shares a `v{version}` tag | Give each package its own [[package]] `tag-template` (and `previous-tag-templates` for the shared `v{version}` tags). |
| E196 | `--artifact-target` triple is invalid | Use distinct, non-empty Rust target triples. |
| E198 | `[release]` has no forge repository: origin is not a GitHub repository and no `forge-repository` is set | Point origin at the GitHub repository, or set `[release] forge-repository`. |
| E200 | Generated workflow file already exists; `callisto init` refuses to overwrite it | Remove or edit the existing file directly; `callisto init` never merges into it. |
| E201 | Couldn't resolve `callisto@{version}` to a commit on `orin-dx/callisto` | check network access to github.com, or run `callisto init --no-workflow` to skip workflow generation |
| E202 | `callisto init` cannot generate a release workflow for this workspace | omit --workflow and write .github/workflows/callisto-release.yml by hand |
| E203 | Package declares platform targets and also ships `[[release.artifact]]` binaries; only one is allowed | Build the native addon and the release binaries from separate packages, or drop one of the two declarations. |
| E204 | napi package needs exactly one napi `cdylib` crate matching its binary name, and none or more than one candidate exists | Set `napi.binaryName` in package.json to the `[lib] name` (or package name with `-` as `_`) of the one crate that builds the addon. |
| E205 | Fixed group aligns on a tagged member that has no base version in the workspace | Ensure the tagged group member is still a live workspace package, or re-tag against a current member. |
| E206 | Fixed group has no live members with a base version to align on | Ensure at least one member of the fixed group resolves to a workspace package. |
| E207 | Computed bump for a package would move its version backwards | This indicates a corrupted alignment base (bad tag, pre.json, or group config); verify release state before retrying. |
| E208 | A lockfile refresh command exited non-zero while applying the version plan | Run `<refresh_command>` to see the full failure, fix it, then re-run `callisto version`. |
| E245 | `pre.json` records a bare name that now names several packages, and none was the only one when `pre.json` was added | In `pre.json` `initialVersions`, rename the `<key>` key to the qualified id of the package it was recorded for. |
| E246 | Version dependency edge involves incompatible version grammars | Use the same version grammar on both sides of the dependency edge, or drop the edge. |
| E247 | On-disk versions changed since the version plan was generated | Regenerate the version plan against the current workspace state before applying it. |
| E305 | `pre.json` records two entries for the same package (a bare or alternate key and the qualified key) with different versions | In `pre.json` `initialVersions`, keep one entry for this package: delete `<key>` or `<other_key>`, whichever holds the wrong baseline, or give both the same version. |
| E306 | The Python build, `npm pack` or artifact manifest for a package did not provide the files its release publishes: no wheel or sdist, no tarball named for the version, or no sealed set while a manifest is present | A Python release publishes an sdist and a wheel, built with `python -m build --sdist --wheel`. An npm release publishes the one tarball `npm pack` names after the package and version, packed by `callisto release pack-npm` and sealed by `callisto release artifact-manifest --seal-npm` in a job without registry credentials. Make the build produce it for this version, then re-run the release. |
| E307 | PyPI holds a file with different bytes than the file this release is publishing: one this run uploaded, or one the build job sealed | The file is either one this run just uploaded or one the build job sealed. PyPI never reuses a filename, so this release cannot be completed with a different file under that name: yank the release if it is wrong and release a new version. |

## callisto-cli

| Code | Meaning | Fix |
| --- | --- | --- |
| E211 | Wraps a registry client error (message is the underlying error's own text) | verify registry credentials/authentication and network connectivity, then retry |
| E212 | Wraps a `.changeset/pre.json` parse error (message is the underlying error's own text) | Check that .changeset/pre.json is valid JSON and was not partially written. |
| E213 | An I/O error, optionally naming the path being accessed | check that the path exists and that you have permission to access it |
| E214 | Refusing to prompt interactively: prompts need a terminal on stdin and stderr and `--format text`, and `--package` was not given | pass --package <ecosystem>/<name>:<severity> (repeatable) and --summary <text> |
| E215 | Release intent's schema version doesn't match what this build reads | re-run `callisto release plan` to derive a fresh intent: an intent is bound to one build's operation graph and is never reused across versions |
| E219 | Release intent declares no binary artifact slots; no artifact manifest can be created | plan the release with --orchestration-revision and --artifact-repository so the intent declares artifact slots |
| E220 | Artifact manifests require a Git commit release source | plan the release from a Git commit source |
| E221 | A declared artifact isn't a regular file directly in the artifact directory | place the built asset as a plain file (not a symlink or directory) directly in the artifact directory |
| E222 | A declared artifact resolves outside the artifact directory | remove symlinks so every asset resolves inside the artifact directory |
| E223 | Cannot create the artifact manifest | check that the artifact directory holds exactly the assets the intent declares |
| E224 | `--from-release-commit` value is not a valid merged release commit | pass the full commit SHA of the merged release commit |
| E225 | `--decision` file is outside the selected `--source-root` | point --decision at a file inside the source root selected with --source-root |
| E226 | `--decision` path is invalid | pass a repository-relative decision path without `..` components |
| E227 | `--package` value is not a valid ecosystem-qualified package identity | name each package as <ecosystem>/<name>, for example cargo/callisto-cli |
| E228 | `--orchestration-revision` value is invalid | pass the full commit SHA of the orchestration workflow revision |
| E229 | `--artifact-repository` value is invalid | pass the forge repository as <owner>/<repo> |
| E230 | `--artifact-repository` doesn't match an explicit `[release].forge-repository` in callisto.toml | plan with an --artifact-repository matching [release].forge-repository in callisto.toml |
| E231 | Product release planning requires both `--orchestration-revision` and `--artifact-repository` | pass both --orchestration-revision and --artifact-repository |
| E232 | `--artifact-manifest`/`--artifact-dir` given, but the intent declares no artifact slots and the manifest seals no Python files | drop --artifact-manifest and --artifact-dir for an intent without artifact slots or sealed Python files |
| E233 | Intent declares artifact slots or the manifest seals Python files, but `--artifact-manifest`/`--artifact-dir` are missing | pass both --artifact-manifest and --artifact-dir |
| E234 | Release run envelope is not valid for this intent | re-check the orchestration revision and artifact manifest against the intent |
| E235 | Cannot issue the terminal release receipt | re-run `callisto release execute`; it adopts effects that already landed |
| E236 | Release intent file is invalid | re-run `callisto release plan` to derive a fresh intent |
| E237 | Artifact manifest file is invalid | re-run `callisto release artifact-manifest` to regenerate it |
| E238 | A release JSON file (intent, decision, snapshot, manifest, preview) is not well-formed | check the file is complete, well-formed JSON |
| E239 | This workspace cannot release locally | release it from CI with `callisto release plan`, `callisto release artifact-manifest`, then `callisto release execute`; `callisto release --dry-run` still previews it locally |
| E240 | Refusing to prompt interactively: prompts need a terminal on stdin and stderr and `--format text`, so `init` needs flags, and required flags are missing | re-run `callisto init --yes` with the listed flags, or run it in a terminal to be asked |
| E241 | `init --yes` is missing required flag(s) | supply the listed flags; see `callisto init --help` |
| E242 | `--workflow` and `--no-workflow` are mutually exclusive | pass only one of --workflow or --no-workflow |
| E243 | `pre enter` was run while `.changeset/pre.json`'s mode is already `pre` | run `callisto pre exit` first |
| E244 | `pre exit` was run with no `.changeset/pre.json` on disk | callisto pre enter <tag> |
| E269 | An interactive prompt (selection, confirmation, or text input) failed | pass flags explicitly to skip interactive prompts, or run in a terminal |
| E270 | `add --package` value is not a `name:severity` pair | pass a colon-separated pair, for example `cargo/foo:patch` |
| E271 | `add --package` severity is not `none`, `patch`, `minor`, or `major` | pass one of: none, patch, minor, major |
| E272 | `add` found no packages in the workspace to select from interactively | check that callisto.toml and package manifests are discoverable from the current directory |
| E273 | `add`'s interactive wizard ended with no packages selected | select at least one package, or pass `--package` flags instead of running interactively |
| E274 | `add --package` was given with no `--summary` in non-interactive mode | pass `--summary "description"` alongside `--package` |
| E275 | `add --summary` is empty or whitespace-only | provide a non-empty description of the change |
| E276 | `version --emit-decision` or `--emit-preview` was run with `--dry-run`, but emitting the file writes it | remove --dry-run, or drop --<flag> |
| E277 | `--strict` escalated one or more workspace graph diagnostics to errors | resolve each listed diagnostic, or drop --strict if it is expected |
| E279 | `pre enter` was given an empty or whitespace-only tag | pass a non-empty tag, for example `callisto pre enter beta` |
| E280 | `pre exit` was run after prerelease mode was already exited | run `callisto version` to finalize the release |
| E281 | A `release-pr` `--decision`/`--snapshot` argument given inline or on stdin is not valid JSON | check the JSON is well-formed and matches the expected schema |
| E283 | `help` named a subcommand that doesn't exist | run `callisto --help` to list commands |
| E298 | `init --product-package` given without `--artifact-target` | drop --<flag>, or pass --artifact-target to ship the product's binaries |
| E299 | `init --workflow`/`--artifact-target` given without a hosted `origin` remote | Missing: add it with `git remote add origin <url>`. Not hosted: use an https:// or ssh://git@ URL, or git@host:owner/repo, without credentials; inspect with `git remote get-url --push --all origin`, fix with `git remote set-url --push origin <url>`. Then re-run init. |
| E342 | `init` found a Changesets config that leaves `access` restricted or absent, and scoped npm packages with no `publishConfig.access` that callisto would publish as public | set `publishConfig.access` in each listed package.json (`restricted` keeps it private to the scope, `public` confirms it), or pass --yes to publish them as public |
| E343 | An interactive prompt was cancelled with Esc or Ctrl-C; nothing was written. The process exits 130 | nothing was written; run the command again, or pass flags explicitly to skip the prompts |
| E308 | `release build-python` or `artifact-manifest --seal-python` on an intent that publishes no Python package, `release pack-npm` or `--seal-npm` on one that publishes no npm package, or `release package-cargo` on one that publishes no crate | drop --seal-python and `release build-python` for an intent without a Python publish, --seal-npm and `release pack-npm` for one without an npm publish, or `release package-cargo` for one without a crate publish |
| E309 | `release artifact-manifest`, `release plan`, `release execute`, `release-pr commit-plan`, `release build-python`, `release pack-npm` or `release package-cargo` was run with `--dry-run`, which it refuses | re-run `callisto <command>` without --dry-run |
| E310 | Failed to read manifest `<path>`: <message> | Make the manifest readable UTF-8 text; a workspace member's manifest is never skipped. |
| E311 | Invalid workspace membership in `<path>`: <message> | Make `members`/`exclude` (Cargo, uv) or `workspaces`/`packages` (npm, pnpm) an array of valid glob strings; Callisto will not guess which packages a malformed workspace admits. |
| E312 | Package `<path>` is reached through a symbolic link, which Git cannot stage | Replace the link with the real directory, or list it in a .gitignore under the workspace root so discovery skips it; Callisto cannot commit a version bump to a file beneath a symbolic link. |
| E313 | The workspace is incomplete: N manifest(s) could not be resolved | Fix or remove the manifests named above and re-run; Callisto will not plan a release from a partial workspace. |
| E314 | Cannot apply the version plan: N file(s) cannot be written, so nothing was changed | Fix the files named above (a missing file, permissions, a symbolic link Git cannot stage, or a path a .gitignore ignores) and re-run; no manifest, changelog or changeset was touched. |
| E315 | Commit-based version inference needs the full Git history, but this repository is a shallow clone | Fetch the full history (`git fetch --unshallow`, or `fetch-depth: 0` for actions/checkout), or give the packages that need no commit inference `release-trigger = "changeset"`. |
| E316 | A package reference uses the colon form (`cargo:foo`). The slash form is the only qualified spelling in `callisto.toml`, changesets, `pre.json` and command-line arguments. | Write the ecosystem and name with a slash: `<canonical>`. |
| E317 | A package named in `callisto.toml`, or in `add --package` or `matrix --package`, has no ecosystem (`foo`). Those places accept no other form; changeset entries keep native names. | Write the ecosystem and name with a slash, such as `cargo/<given>`, `npm/<given>` or `pypi/<given>`. |
| E319 | A dependency spec is out of range of the new version and cannot be rewritten mechanically (an npm range with spaces, `||`, a hyphen or a wildcard, or a Cargo range whose upper bound excludes the new version) | Edit the range in <manifest> so it covers <version> (Callisto rewrites only single-operator ranges), then re-run. |
| E320 | A local release would tag a version the registry already holds on a commit whose files differ from the commit that set it, or whose version commit is not in this history. The fix names the commit to check out (`git checkout --detach <sha>`); `callisto release` then adopts the published version and tags that commit. When no commit is named, check out the commit that was published, or tag it by hand. | <fix> |
| E321 | A `[registries.<name>]` entry for a custom registry has no `kind` | Add `kind = "cargo"`, `kind = "npm"` or `kind = "pypi"` to `[registries.<registry>]`. Only the predeclared `crates-io`, `npm` and `pypi` registries may leave it out. |
| E322 | A first release's version is already on the registry under a different repository, so the name belongs to another project | This looks like another project's package: this repository has never released `<package>`, yet the registry holds that version for a different repository. Rename the package. If it is yours (it moved repositories), tag the commit that set this version by hand and run `callisto release` again. |
| E323 | A first crates.io release of a crate with no `description`, or neither `license` nor `license-file` | Add <missing> to the package's Cargo.toml (or inherit it from `[workspace.package]`), commit it, and run `callisto release` again. Nothing has been published. |
| E324 | A `snapshot --tag` is empty or has a character other than a letter, digit or `-`; a `pre enter` tag has an empty `.`-separated part or such a character | Pass a tag such as `canary` or `pr-42`; it becomes part of the pre-release version. |
| E327 | `release pending --from` is not a full 40-character hexadecimal commit SHA | pass the full 40-character hexadecimal SHA, for example the `source` of an entry from `callisto release pending` |
| E329 | `add --package` names the same package more than once (even with different severities) | pass each package once, with the one severity the change needs |
