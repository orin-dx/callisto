# Migrating from Changesets

Callisto reads existing `.changeset/*.md` files and `.changeset/pre.json` directly from `@changesets/cli` 2.x and 3.x. You do not need to rewrite pending changesets.

## Day-1 migration checklist

1. **Run `callisto init`.** Callisto reads `.changeset/config.json`, converts supported settings into `callisto.toml`, and generates `.github/workflows/callisto-release.yml` (for a GitHub `origin`). Review any warnings it prints about settings that need manual follow-up.
2. **Check scoped npm package access.** Callisto publishes scoped npm packages with `--access public` by default. If `.changeset/config.json` left `access` unset or `"restricted"`, `callisto init` stops with `E342` for any scoped package missing `publishConfig.access` in `package.json`. Add `"publishConfig": { "access": "restricted" }` (or `"public"`) to each listed `package.json`, or pass `--yes` to confirm public publishing.
3. **Move `prepublishOnly` scripts to `prepack`.** Callisto packs npm packages in a credential-free job and publishes with `npm publish <tarball> --ignore-scripts`. Because `prepublishOnly`, `publish`, and `postpublish` do not run, move any build or codegen step into `prepack` (or `prepare`).
4. **Update ignored packages.** Changesets' `ignore` list is not copied to `callisto.toml` automatically. Callisto still versions those packages; add a `[[package]]` rule with `publish-to = ["none"]` for any package that must not publish.
5. **Drop `@changesets/changelog-github` and custom changelog plugins.** Callisto's default `grouped` changelog layout writes dated headings, GitHub compare links, and PR `#N` links automatically from Git history and your GitHub repository.
6. **Delete old Changesets config and workflow.** Remove `.changeset/config.json`, remove any workflow calling `changesets/action`, and uninstall `@changesets/cli` and `@changesets/changelog-*` from `package.json` if nothing else uses them.
7. **Enable GitHub Actions PR permissions and secrets.** Turn on **Allow GitHub Actions to create and approve pull requests** in GitHub repository settings and add `NPM_TOKEN` (plus `CARGO_REGISTRY_TOKEN` / `PYPI_TOKEN` if applicable). See [publishing](publishing.md#generated-callisto-workflows).
8. **Verify before merging.** Run `callisto status --check` and `callisto version --dry-run --diff` to confirm the workspace plan matches your expectations.

## Config translation (`.changeset/config.json` -> `callisto.toml`)

`callisto init` translates `.changeset/config.json` from `@changesets/cli` 2.x and 3.x as follows:

| Changesets key | What `callisto init` does |
| --- | --- |
| `fixed` | Writes `[[fixed-group]]` entries named `fixed-<n>`. Globs expand to existing npm packages; add packages created later by hand. Groups using `!`, `{`, `[`, or `(` are skipped with a warning containing a block to review and paste. |
| `linked` | Writes `[[linked-group]]` entries named `linked-<n>` with the same glob expansion and hold-back rules. A linked group overlapping a `fixed` group is held back with a warning; under `--versioning fixed`, both `fixed` and `linked` groups are dropped with warnings. |
| `ignore` | Warns and writes nothing. Ignored packages are still versioned; set `publish-to = ["none"]` in `[[package]]` to prevent publishing. |
| `access` | Writes nothing. Without `--yes`, `init` refuses (`E342`) when `access` is `restricted` or absent and a scoped npm package has no `publishConfig.access`. Set `publishConfig.access` in each `package.json` or pass `--yes`. |
| `baseBranch` | Sets the `on.push.branches` filter in the generated workflow. |
| `updateInternalDependencies` | Warns and writes nothing. Callisto always raises dependency ranges on dependents released alongside a dependency. |

Other keys (`changelog`, `commit`, `privatePackages`, `snapshot`) emit a warning during `init` so nothing is silently ignored.

## Format compatibility

- **Changeset files (`.changeset/*.md`):** Fully compatible with `@changesets/cli` 2.x and 3.x, including the reserved `_` metadata key (3.1). Bare npm package names continue to work unless another ecosystem in the same workspace has a package with the same name, in which case use `npm/<name>`.
- **Prerelease state (`.changeset/pre.json`):** Callisto reads both 2.x (`mode`, `tag`, `initialVersions`, `changesets`) and 3.x (`mode`, `tag`, with applied notes under `.changeset/pre/`) shapes and writes back in the shape it read. New cycles started by `callisto pre enter` write the 2.x shape.
- **Package references in `callisto.toml` and CLI flags:** Unlike `.changeset/*.md`, `callisto.toml` and CLI flags always require ecosystem-qualified names (`npm/my-pkg`, `npm/@scope/pkg`, `cargo/my-crate`, `pypi/my-pkg`).
