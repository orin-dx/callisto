# Configuration reference

Every key `callisto.toml` accepts, from `crates/callisto-graph/src/config/{raw,resolve,groups}.rs`. Unknown keys are rejected (`#[serde(deny_unknown_fields)]`).

This reference describes current keys, not the unimplemented parts of the [polyglot design](architecture/polyglot-v1.md). Every package named in this file must be written `cargo/name`, `npm/@scope/name` or `pypi/name`; a bare name is E317 and the colon form is E316. No release-owner, generic build-input or per-file PyPI configuration exists.

## Top-level tables

| Table | Type | Required | Meaning |
| --- | --- | --- | --- |
| `[changesets]` | table | no | Where changesets live |
| `[cascade]` | table | no | Dependency-bump cascade policy |
| `[validation]` | table | no | Status/version validation policy |
| `[changelog]` | table | no | Layout of the changelog sections `callisto version` writes |
| `[release]` | table | no | Product binary release declaration |
| `[registries]` | table of tables | no | Registry endpoint overrides |
| `[[package]]` | array of tables | no | Per-package overrides, matched by exact name or by glob |
| `[[fixed-group]]` | array of tables | no | Packages that version in lock-step |
| `[[linked-group]]` | array of tables | no | Packages that share severity, not version |

## `[changesets]`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `dir` | string | `.changeset` | Workspace-root-relative changeset directory. Forward-slash-separated only; rejected if absolute or containing `..` (E116). |

Example: `dir = ".changeset"`.

## `[cascade]`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `mode` | string (`"out-of-range"` \| `"always"`) | `"out-of-range"` | When a dependency bump forces a cascading bump on dependents |
| `bump-severity` | string (`"patch"` \| `"minor"`) | `"patch"` | Severity applied to a cascaded bump |
| `peer-escalation` | bool | `false` | Escalate an out-of-range peer-dependency bump to a major bump for the dependent; off, the dependent gets `bump-severity` |
| `preserve-npm-ranges` | bool | `true` | Keep existing npm semver range operators (`^`, `~`) when rewriting dependency versions |

Example:
```toml
[cascade]
mode = "out-of-range"
bump-severity = "patch"
peer-escalation = true
preserve-npm-ranges = true
```

## `[validation]`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `allow-empty-changesets` | bool | `false` | Allow `callisto version` to run with zero pending changesets (also settable per-invocation via `--allow-empty-changesets`) |

## `[changelog]`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `layout` | string (`"grouped"` \| `"flat"`) | `"grouped"` | `grouped` writes a date line (with a compare link when the repository is known, from `[release] forge-repository` or else the GitHub `origin` remote, and the previous version has a tag), then `### Major Changes`, `### Minor Changes` and `### Patch Changes` groups, omitting empty ones; changeset headlines gain a `([#N](https://github.com/<owner>/<repo>/pull/N))` link when the adding commit names a PR and the repository is known (or `(#N)` without a repository); dependency updates sit under Patch Changes; a package that only released with its group has no groups, just that line. `flat` writes one bullet list under the version heading with no date line or PR links, as before layouts existed. Sections already in a changelog are never rewritten. |

Example: `layout = "flat"`.

## `[release]`

Credentials and registry endpoints are deliberately excluded — this table only declares immutable intent slots; execution receives credentials from its caller.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `product-package` | string | required | Ecosystem-qualified package whose binaries ship as release assets, e.g. `cargo/callisto-cli` |
| `forge-repository` | string | origin's GitHub repository | `owner/repo` the product release publishes to; a release always publishes to origin's GitHub repository, so the key changes only the compare-link repository when it differs from origin's |
| `targets` | array of strings | `[]` | Target triples the product is built for. Needs `asset-name` |
| `asset-name` | string | none | Names each of `targets`; `{target}` is the only placeholder. Needs `targets` |
| `[[release.artifact]]` | array of tables | `[]` | Another package's artifact, or an irregular name such as a Windows `.zip` (see below) |

At least one target or artifact is required. A target in `targets` that a `[[release.artifact]]` also names for the same package is an error (E197).

### `[[release.artifact]]`

| Key | Type | Required | Meaning |
| --- | --- | --- | --- |
| `package` | string | yes | Ecosystem-qualified package that builds this artifact (need not be `product-package`) |
| `target` | string | yes | Opaque target triple — passed through to the builder, never parsed by Callisto |
| `asset-name` | string | yes | Exact GitHub release asset filename |

Example (this repo's own `callisto.toml`):
```toml
[release]
product-package = "cargo/callisto-cli"
targets = ["aarch64-apple-darwin", "x86_64-apple-darwin", "x86_64-unknown-linux-gnu"]
asset-name = "callisto-{target}.tar.gz"

[[release.artifact]]
package = "cargo/callisto-cli"
target = "x86_64-pc-windows-msvc"
asset-name = "callisto-x86_64-pc-windows-msvc.zip"
```

## `[registries]`

Keyed by registry name: letters, digits, `-` and `_`, not starting with `-`. Three registries are predeclared: `crates-io` (kind `cargo`), `npm` (kind `npm`) and `pypi` (kind `pypi`). They exist even without a `[registries]` table; a `[registries.<predeclared>]` entry configures that registry and may leave `kind` out. Any other name fails with E325 when it is not a valid name, is a `publish-to` word (`github-release`, `none`), or is the old `cratesIo` spelling.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `registries.<name>.kind` | string (`"cargo"` \| `"npm"` \| `"pypi"`) | required, except for `crates-io`, `npm` and `pypi`, which default to their own kind | Registry ecosystem. A custom registry without it fails with E321. A predeclared registry given another kind fails with E334 |
| `registries.<name>.url` | string | none | Registry endpoint override. For `npm` it is the registry the publish and the confirmation use. For `pypi` it is the simple index Callisto reads, and the upload endpoint unless `publish-url` is set. A `cargo` registry rejects it with E336: cargo takes its URL from `.cargo/config.toml`, and a package publishes to the registry by naming it in `publish-to` |
| `registries.<name>.publish-url` | string | `url` | `pypi` only: the endpoint Twine uploads to when it differs from the index. Same HTTPS rules as `url` |
| `registries.<name>.publish-timeout` | string | `15m` | The longest one publish command (`cargo publish`, `npm publish`, `twine upload`) may run before Callisto stops it with E025. Same format and range as `confirm-timeout` |
| `registries.<name>.confirm-timeout` | string | `6m` for `npm` and `pypi`, `2m` for `cargo` | How long Callisto waits for a version it just published to appear on the registry before failing with E157. A whole number with `s`, `m` or `h`, from `1s` to `1h`. npm serves package documents from a cache that can answer stale for up to 5 minutes; raise it for a slower registry, and keep the release job's `timeout-minutes` above it |

For `pypi`, set `publish-url` when the index and the upload endpoint differ, for example `url = "https://test.pypi.org/simple"` with `publish-url = "https://test.pypi.org/legacy/"`; see [Python support limits](publishing.md#current-python-support-limits).

A named `kind = "npm"` or `kind = "pypi"` registry cannot be a `publish-to` target (E330). A named npm registry's `url` only approves a package's `publishConfig.registry`; a named pypi registry does nothing yet.

Example:
```toml
[registries.internal-npm]
kind = "npm"
url = "https://npm.internal.example.com"
```

A private Cargo registry is declared under `[registries]` in `callisto.toml` and its URL is defined in `.cargo/config.toml` under `[registries.internal-crates]`. A crate targets it either through `publish = ["internal-crates"]` in `Cargo.toml` or through `publish-to` in `[[package]]`:
```toml
[registries.internal-crates]
kind = "cargo"

[[package]]
match = "cargo/my-crate"
publish-to = ["internal-crates"]
```

## `[[package]]`

A `match` is either exact or a glob; a `match` containing any of `*?[]{}` is a glob. An exact `match` is an ecosystem-qualified id: the package's own name in that ecosystem, which for a dual package can differ per ecosystem. A glob `match` is an ecosystem-qualified glob, compared with each package's name in that ecosystem, and can match many packages at once; a rule for several ecosystems is one rule per ecosystem.

An exact rule wins over any glob, whatever the declaration order. Otherwise the first matching rule in declaration order wins. The winning rule applies whole: fields are not merged across rules.

`[[package-set]]` is no longer a key: it is E325. Rename each `[[package-set]]` to `[[package]]`; its `match` already holds a glob.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `match` | string | required | `ecosystem/name`, or `ecosystem/glob`. The ecosystem is `cargo`, `npm` or `pypi`; a name without one is E317. |
| `release-trigger` | string (`"changeset"` \| `"auto"`) | none — every field here is an `Option`; omitted means "use this package's own default", not a config-level default | What causes this package to be considered for release |
| `publish-to` | array of strings (`"github-release"` \| `"none"`, or a registry name: `"crates-io"`, `"npm"`, `"pypi"` or a `kind = "cargo"` `[registries]` entry) | none | Where this package publishes. Any other value fails with E330 |
| `tag-template` | string | none | Git tag template, e.g. `"callisto@{version}"` |
| `previous-tag-templates` | array of strings | `[]` | Exact `match` only; a glob is E338. Earlier tag templates checked (in order) for this package's last release tag, only if `tag-template` finds none. They are matched by name only, so this is how a renamed package claims the tags it made under its old name |
| `changelog` | string | none | Changelog path, relative to the package's own root. Forward-slash-separated only; rejected if absolute or containing `..` (E113). |
| `pre-major-inference` | string (`"off"` \| `"conservative"` \| `"conservative-feat"`) | `"off"` | Pre-1.0 severity-downgrade policy: `conservative` downgrades an inferred Major to Minor; `conservative-feat` also downgrades Minor to Patch |

Example (this repo's own `callisto.toml`):
```toml
[[package]]
match = "cargo/callisto-cli"
publish-to = ["crates-io", "github-release"]
tag-template = "callisto@{version}"
previous-tag-templates = ["callisto-cli@{version}"]
```

## `[[fixed-group]]` and `[[linked-group]]`

Neither has a config-level default for its fields — both are required when the block is present.

| Key | Type | Required | Meaning |
| --- | --- | --- | --- |
| `name` | string | yes | Group identifier, unique across both fixed and linked groups |
| `members` | array of strings | yes, non-empty | `ecosystem/name` of each package in the group. A platform package is named by its native name |

`[[fixed-group]]`: all members release together at one version, the highest member version bumped by the group's highest severity. `[[linked-group]]`: only members that release anyway move, each to the highest member version bumped by the highest severity among them; the rest keep their version. Both match Changesets `fixed` and `linked`. Both currently require compatible version grammars; neither is an automatic cross-language version converter.

Example (this repo's own `callisto.toml`):
```toml
[[fixed-group]]
name = "workspace"
members = ["cargo/callisto-model", "cargo/callisto-manifests", "cargo/callisto-graph", "cargo/callisto-cli", "cargo/callisto-fixtures"]
```

## Migrating from Changesets

`callisto init` reads `.changeset/config.json` from `@changesets/cli` 2.x and 3.x. The `.changeset/*.md` files need no conversion.

| Changesets key | `init` does |
| --- | --- |
| `fixed` | Writes `[[fixed-group]]` entries named `fixed-<n>`. Names are npm package names. Globs expand to the npm packages that exist now, so add packages created later by hand. A group using `!`, `{`, `[` or `(` (negation, braces, classes, extglobs) is not written: the warning gives the block to paste once you have checked its members. |
| `linked` | Writes `[[linked-group]]` entries named `linked-<n>` with the same npm glob expansion and hold-back rules as `fixed`. A linked group that overlaps a `fixed` group is held back with a warning so the generated config stays valid; under `--versioning fixed`, both `fixed` and `linked` groups are dropped with warnings. |
| `ignore` | Warns and writes nothing. An ignored package is still versioned; `publish-to = ["none"]` stops its publishing. |
| `access` | Writes nothing. Without `--yes`, `init` refuses (E342) when `access` is `restricted` or absent and a scoped npm package has no `publishConfig.access`, because callisto publishes it as public. Set `publishConfig.access` in each package.json, or pass `--yes`. |
| `baseBranch` | Sets the branch filter of the generated workflow. |
| `updateInternalDependencies` | Warns and writes nothing. Callisto always raises the ranges of dependents released with the dependency. |

Every other key (`changelog`, `commit`, `privatePackages`, `snapshot`) gets a warning, so nothing is dropped silently.

## Identity and defaults

Unspecified package fields are filled during graph construction: the release trigger defaults to changesets, the changelog to the package directory, and publish targets to those declared by its manifests. Default tags use the display id, so newly created tags become qualified after name promotion; historical bare tags use the ownership fallback described in [identity](architecture/identity.md). Canonical references alone do not repair the open rename/demotion failures.
