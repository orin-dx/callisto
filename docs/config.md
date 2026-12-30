# Configuration reference

Every key `callisto.toml` accepts. Unknown keys are rejected (`E325`) so typos fail immediately instead of being ignored.

Every package named in `callisto.toml` must be ecosystem-qualified: `cargo/name`, `npm/name`, `npm/@scope/name`, or `pypi/name` (a bare name fails with `E317`; the colon form `cargo:name` fails with `E316`).

## Minimal example

Most workspaces start with `callisto init`, which writes a minimal file like this:

```toml
[changesets]
dir = ".changeset"

[cascade]
mode = "out-of-range"
bump-severity = "patch"
```

## Top-level tables

| Table | Type | Required | Meaning |
| --- | --- | --- | --- |
| `[changesets]` | table | no | Where changesets live |
| `[cascade]` | table | no | Dependency-bump cascade policy |
| `[validation]` | table | no | Status and version validation policy |
| `[changelog]` | table | no | Layout of changelog sections written by `callisto version` |
| `[release]` | table | no | Product binary release declaration |
| `[registries]` | table of tables | no | Registry endpoint and timeout overrides |
| `[[package]]` | array of tables | no | Per-package overrides, matched by exact name or glob |
| `[[fixed-group]]` | array of tables | no | Packages that always version in lock-step |
| `[[linked-group]]` | array of tables | no | Packages that align version and severity among members releasing together |

## `[changesets]`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `dir` | string | `.changeset` | Workspace-root-relative changeset directory. Forward-slash-separated only; rejected if absolute or containing `..` (`E116`). |

Example: `dir = ".changeset"`.

## `[cascade]`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `mode` | `"out-of-range"` \| `"always"` | `"out-of-range"` | When a dependency bump triggers a cascading bump on dependents |
| `bump-severity` | `"patch"` \| `"minor"` | `"patch"` | Severity applied to a cascaded bump |
| `peer-escalation` | bool | `false` | Escalate an out-of-range peer-dependency bump to a major bump for the dependent; when `false`, the dependent gets `bump-severity` |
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
| `allow-empty-changesets` | bool | `false` | Allow `callisto version` to run with zero pending changesets (also settable per invocation via `--allow-empty-changesets`) |

## `[changelog]`

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `layout` | `"grouped"` \| `"flat"` | `"grouped"` | Changelog section layout for new entries |
| `repository` | string | `origin`'s GitHub repository | `owner/repo` that compare and pull request links point at; releases always go to `origin`'s GitHub repository |

- **`grouped` (default):** Writes a date line (with a GitHub compare link when the repository is known from `repository` or the GitHub `origin` remote and the previous version has a tag), then `### Major Changes`, `### Minor Changes`, and `### Patch Changes` sections (omitting empty ones). Changeset headlines gain `([#N](https://github.com/<owner>/<repo>/pull/N))` when the commit adding the changeset names a PR and the repository is known (or `(#N)` without a repository). Dependency updates appear under Patch Changes; a package bumped solely with its group gets a single group line.
- **`flat`:** Writes a single bullet list under the version heading with no date line or PR links.

Existing sections in a `CHANGELOG.md` file are never rewritten.

Example: `layout = "flat"`.

## `[release]`

Declares product binary assets attached to a GitHub release, which always goes to `origin`'s GitHub repository. Registry credentials and endpoints do not belong here — see [`publishing.md`](publishing.md).

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `product-package` | string | required | Ecosystem-qualified package whose binaries ship as GitHub release assets, e.g. `cargo/callisto-cli` |
| `targets` | array of strings | `[]` | Target triples the product is built for; requires `asset-name` |
| `asset-name` | string | none | Asset filename template for `targets`; `{target}` is the only placeholder; requires `targets` |
| `[[release.artifact]]` | array of tables | `[]` | Another package's artifact, or an irregular filename such as a Windows `.zip` |

At least one target or `[[release.artifact]]` entry is required. Naming the same package and target in both `targets` and `[[release.artifact]]` fails with `E197`.

### `[[release.artifact]]`

| Key | Type | Required | Meaning |
| --- | --- | --- | --- |
| `package` | string | yes | Ecosystem-qualified package that builds this artifact (need not be `product-package`) |
| `target` | string | yes | Target triple passed to the builder |
| `asset-name` | string | yes | Exact GitHub release asset filename |

Example:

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

Keyed by registry name (letters, digits, `-`, and `_`, not starting with `-`). Three registries are predeclared even without a `[registries]` table: `crates-io` (`kind = "cargo"`), `npm` (`kind = "npm"`), and `pypi` (`kind = "pypi"`). A `[registries.<predeclared>]` block configures timeouts or endpoints for that registry and may omit `kind`. Invalid names, reserved `publish-to` words (`github-release`, `none`), or the retired `cratesIo` spelling fail with `E325`.

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `registries.<name>.kind` | `"cargo"` \| `"npm"` \| `"pypi"` | required for custom registries; inferred for `crates-io`, `npm`, `pypi` | Registry ecosystem (`E321` if missing on a custom registry; `E334` if mismatched on a predeclared one) |
| `registries.<name>.url` | string | none | Registry HTTPS endpoint. For `npm`, used for publish and confirmation (and to approve `publishConfig.registry`). For `pypi`, the simple index URL and default `uv publish` upload URL. Rejected on `cargo` registries (`E336`), which read URLs from `.cargo/config.toml` |
| `registries.<name>.publish-url` | string | `url` | `pypi` only: `uv publish` upload URL when different from the simple index (`E335` on non-PyPI registries) |
| `registries.<name>.publish-timeout` | string | `15m` | Maximum time a single publish command may run before timing out (`E025`). Format: whole number + `s`, `m`, or `h`, from `1s` to `1h` (`E337`) |
| `registries.<name>.confirm-timeout` | string | `6m` (`npm`, `pypi`), `2m` (`cargo`) | How long Callisto waits for a published version to appear on the registry before failing (`E157`). Same format and range as `publish-timeout`. Keep the CI job's `timeout-minutes` higher |

For TestPyPI or indexes with separate upload URLs, set both `url` and `publish-url` (for example `url = "https://test.pypi.org/simple"` and `publish-url = "https://test.pypi.org/legacy/"`).

A named custom `npm` or `pypi` registry cannot be listed in `publish-to` (`E330`); a named `npm` registry's `url` approves matching `publishConfig.registry` entries in `package.json`.

Example (private npm registry):

```toml
[registries.internal-npm]
kind = "npm"
url = "https://npm.internal.example.com"
```

Example (private Cargo registry, with URL defined in `.cargo/config.toml` under `[registries.internal-crates]`):

```toml
[registries.internal-crates]
kind = "cargo"

[[package]]
match = "cargo/my-crate"
publish-to = ["internal-crates"]
```

## `[[package]]`

A `match` containing any of `*?[]{}` is a glob; otherwise it is an exact ecosystem-qualified package ID. Exact rules always beat globs regardless of declaration order; otherwise the first matching glob wins. The winning rule applies as a whole (fields are not merged across rules).

| Key | Type | Default | Meaning |
| --- | --- | --- | --- |
| `match` | string | required | `ecosystem/name` or `ecosystem/glob` (`cargo`, `npm`, or `pypi`; bare names fail with `E317`) |
| `release-trigger` | `"changeset"` \| `"auto"` | `"changeset"` | `"changeset"` releases from changesets; `"auto"` infers bumps from conventional commits |
| `publish-to` | array of strings | manifest defaults | Publish targets: `"crates-io"`, `"npm"`, `"pypi"`, `"github-release"`, `"none"`, or a `kind = "cargo"` registry name (`E330` otherwise) |
| `tag-template` | string | `{name}@{version}` (or `ecosystem/name@{version}` on collision) | Git tag template, e.g. `"callisto@{version}"` |
| `previous-tag-templates` | array of strings | `[]` | Exact `match` only (`E338` on globs). Earlier tag templates checked in order if `tag-template` finds no prior tag, letting a renamed package keep its release history |
| `changelog` | string | `CHANGELOG.md` in package root | Package-root-relative changelog path; forward-slash-separated, no `..` (`E113`) |
| `pre-major-inference` | `"off"` \| `"conservative"` \| `"conservative-feat"` | `"off"` | Pre-1.0 commit-inference policy: `conservative` downgrades Major to Minor; `conservative-feat` also downgrades Minor to Patch |

Example:

```toml
[[package]]
match = "cargo/callisto-cli"
publish-to = ["crates-io", "github-release"]
tag-template = "callisto@{version}"
previous-tag-templates = ["callisto-cli@{version}"]
```

## `[[fixed-group]]` and `[[linked-group]]`

Both fields are required in every group block.

| Key | Type | Required | Meaning |
| --- | --- | --- | --- |
| `name` | string | yes | Unique group identifier across all fixed and linked groups (`E252`) |
| `members` | array of strings | yes, non-empty | Ecosystem-qualified IDs (`ecosystem/name`) of member packages |

- **`[[fixed-group]]`:** All members release together at one version (the highest member version bumped by the group's highest severity).
- **`[[linked-group]]`:** Only members that are releasing anyway move, each aligning to the highest target version among those releasing members (bumped by their highest severity); other members keep their current version.

Both match `@changesets/cli` `fixed` and `linked` semantics and require compatible version grammars (`E107`). A package can belong to at most one group (`E249`).

Example:

```toml
[[fixed-group]]
name = "workspace"
members = ["cargo/callisto-model", "cargo/callisto-manifests", "cargo/callisto-graph", "cargo/callisto-cli", "cargo/callisto-fixtures"]
```

## Migrating from Changesets

Moving from `.changeset/config.json`? See [migrating from Changesets](migrating-from-changesets.md) for the config translation table and day-1 checklist.
