# Publishing: registry authentication

Registry credentials, package manager behavior, provenance, and private registries. For release workflows and recovery, see [`releasing.md`](releasing.md). For `[registries.<name>]` config syntax, see [`config.md`](config.md#registries).

Callisto delegates authentication to native tools (`cargo`, `npm`, and `uv publish`) and passes registry secrets only to the `execute` job.

---

## Generated Callisto workflows

Add only the secrets for the ecosystems your workspace publishes under **Settings -> Secrets and variables -> Actions**:

| Secret | Used by | Notes |
| --- | --- | --- |
| `CARGO_REGISTRY_TOKEN` | `cargo publish` (crates.io) | Passed directly to `cargo` in `execute`. |
| `CARGO_REGISTRIES_<NAME>_TOKEN` | `cargo publish --registry <name>` | Required for custom `[registries.<name>]` Cargo registries (name upper-cased, `-` replaced with `_`). Add it manually to the `execute` job's `env:` block. |
| `NPM_TOKEN` | `npm publish <tarball>` | Configured via an `.npmrc` entry inside `execute`. Leave unset for OIDC trusted publishing. |
| `PYPI_TOKEN` | `uv publish` | Mapped to `UV_PUBLISH_TOKEN` inside `execute`. Leave unset for OIDC trusted publishing. |

When `cargo` is handed a registry token, Callisto also selects Cargo's `cargo:token` provider for that registry, so a repository's `.cargo/config.toml` cannot run a `credential-provider` against it. Export `CARGO_REGISTRY_CREDENTIAL_PROVIDER` (or `CARGO_REGISTRIES_<NAME>_CREDENTIAL_PROVIDER`) to choose another.

An unset or empty secret configures no token, letting native `npm` or `uv publish` fall back to [tokenless trusted publishing](#tokenless-trusted-publishing). Custom npm registries need their own `.npmrc` auth configuration.

For npm packages, `prepack` and `prepare` run in the credential-free pack job. `prepublishOnly`, `publish`, and `postpublish` do not run because Callisto publishes with `npm publish <tarball> --ignore-scripts`; move publish-time build steps into `prepack`.

---

A rerun adopts a version the registry already has. For npm (with a sealed tarball) and crates.io, Callisto warns when that copy differs from what the release builds; it does not stop. A differing PyPI file fails the release.

## First publish

A package that has never been published releases from its manifest version with no changeset. Check these before the first release:

- **Verify name availability.** If another project owns the package name and already holds the version you are releasing under another repository, `callisto release` and `callisto release --dry-run` stop with `E322` naming that repository. A dry run without network access notes that it could not check.
- **Required Cargo metadata.** crates.io requires `description` and `license` (or `license-file`) in `Cargo.toml`. Callisto stops with `E323` before publishing if either is missing.
- **Token permissions for new packages.** A token scoped only to existing packages cannot create a new package. OIDC trusted publishing also generally requires the package (or a PyPI pending publisher) to exist first, so plan for a token-based first publish.
- **Scoped npm packages.** Scoped packages publish with `--access public` by default. For a private scoped package, set `"publishConfig": { "access": "restricted" }` in `package.json`.
- **Rehearse first.** Run `callisto release --dry-run` (works without credentials) to preview every publish in dependency order.

## Pulling a release

Callisto never deletes, yanks, or deprecates published packages. Pulling a bad release is a manual registry action, and the version number cannot be reused:

| Registry | Soft pull | Delete |
| --- | --- | --- |
| crates.io | `cargo yank` hides it from new resolution; existing lockfiles keep working. | Limited to 72 hours after publish, or a single owner, few downloads, and no dependents. |
| npm | `npm deprecate` keeps it installable with a warning. | `npm unpublish` within 72 hours if nothing depends on it; later only with no dependents, under 300 weekly downloads, and a single owner. A used version can never be reused, and removing every version blocks the name for 24 hours. |
| PyPI | Yank (PEP 592) hides it from normal resolution. | Permanent. A filename cannot be reused even after deletion, and deleting a project frees the name. |

Prefer a soft pull, leave the Git tag in place (Callisto treats an existing tag as a release already made), and release a higher version through a normal changeset. If you delete a version that is still the manifest version, `callisto release` will try to finish it and fail; bump the version instead. Yanking does not undo a leaked secret — rotate the secret immediately.

See the registries' rules: [cargo yank](https://doc.rust-lang.org/cargo/commands/cargo-yank.html), [npm unpublish](https://docs.npmjs.com/policies/unpublish), and [PyPI help](https://pypi.org/help/).

## Where a publish goes

A registry entry with no `url` in `callisto.toml` publishes wherever native checkout configuration points (such as `.npmrc` for npm). Callisto honors that so existing private-registry configs keep working; treat changes to `.npmrc` and `.cargo/config.toml` as security-sensitive code review items. A release PR cannot carry such changes because commit verification (`E165`) allows only manifests, lockfiles, changelogs, changesets, and the release decision file.

- **Cargo:** A crate targeting `crates-io` runs `cargo publish`. If `Cargo.toml` sets `publish = ["my-registry"]` or `[[package]]` sets `publish-to = ["my-registry"]` against a `[registries.my-registry]` entry (`kind = "cargo"`), Callisto runs `cargo publish --registry my-registry`, `.cargo/config.toml` supplies the registry URL, and the `execute` job needs `CARGO_REGISTRIES_MY_REGISTRY_TOKEN`. Setting `url` on a Cargo registry in `callisto.toml` is rejected (`E336`).
- **npm (npm, pnpm, yarn, bun):** Setting `url` on an `npm` registry entry in `callisto.toml` configures the registry Callisto publishes to and confirms against (and approves matching `publishConfig.registry` entries). Scoped routing in `.npmrc` (`@scope:registry`) is still respected by `npm`.
- **PyPI:** Setting `url` configures the simple index Callisto reads and (unless `publish-url` is also set) the endpoint `uv publish` uploads to.

---

## npm

### Package managers

An npm package is packed by its workspace's package manager (`npm`, `pnpm`, `yarn` 4, or `bun`) so `workspace:` and `catalog:` ranges are rewritten in the tarball, then published with `npm publish <tarball> --ignore-scripts` (passing `--tag`, `--access`, and `--registry` when set).

- **Authentication and registries:** Because `npm` uploads the tarball, authentication always comes from `NPM_TOKEN` / `.npmrc`. Tokens in `.yarnrc.yml` (`npmAuthToken`) or `bunfig.toml` are not read. Likewise, `npm publish <tarball>` ignores registries configured in `.yarnrc.yml` (`npmPublishRegistry`, `npmRegistryServer`, or under `npmScopes`) or `bunfig.toml`; Callisto refuses those with `E168` before publishing. Set the registry in `package.json` (`publishConfig.registry`) or `.npmrc`.
- **Tarball sealing:** In CI, `callisto release pack-npm` packs each npm package and platform package in a credential-free job, `artifact-manifest --seal-npm` records each tarball's SHA-256, and `execute` verifies the digest before publishing that exact file. Re-running failed jobs reuses the sealed tarballs; "Re-run all jobs" packs again, and a version already on the registry is adopted by version.
- **Manager versions in generated workflows:** Pack and lockfile jobs install `pnpm` or `bun` at the version pinned by `devEngines.packageManager` or `packageManager` (falling back to pnpm 10.34.9 or Bun 1.4.4), and enable `yarn` via `corepack enable yarn`. Where multiple workspaces pin different versions, the highest exact version is installed (pnpm 9.7+ switches per workspace via `packageManager`; Bun, pnpm < 9.7, and `devEngines`-only pins do not). Dependencies install frozen to the lockfile before packing (`pnpm install --frozen-lockfile`, `yarn install --immutable`, `bun install --frozen-lockfile`, or `npm ci`); without a lockfile nothing is installed.

### Provenance

Give the `execute` job `permissions: id-token: write` and set `NPM_CONFIG_PROVENANCE: "true"` in its `env:`. Generated workflows set this automatically when publishing npm packages.

### Tokenless trusted publishing

npm and PyPI support publishing without stored tokens via GitHub Actions OIDC. Callisto preserves the `execute` job's OIDC environment variables and skips token configuration whenever `NPM_TOKEN` or `PYPI_TOKEN` is unset or empty, letting `npm` and `uv publish` authenticate via OIDC.

Hosted OIDC publishing is not yet verified against live registries; rehearse on a throwaway package before relying on it.

1. **Registry side:** Register a trusted publisher on npm (bound to `callisto-release.yml`) or PyPI (repository and `callisto-release.yml`; use a pending publisher for a new package).
2. **Workflow side:**
   - Ensure `execute` has `permissions: id-token: write` (generated workflows include this).
   - Leave `NPM_TOKEN` / `PYPI_TOKEN` unset in repository secrets.
   - npm trusted publishing requires Node 22.14+ and npm 11.5.1+. Add a setup step in `execute` before the publish step:

     ```yaml
     - uses: actions/setup-node@v4 # pin to a commit SHA
       with:
         node-version: '22.14'
     - run: npm install --global npm@^11.5.1
     ```

   - PyPI uploads run `uv publish`. Generated workflows install uv 0.12.19 in `execute` with a SHA-pinned `astral-sh/setup-uv`; manual workflows must provide their own.
3. **Private scoped npm limit:** Without `NPM_TOKEN`, confirmation runs unauthenticated and may receive `404` on a restricted scoped package after publishing.
4. **Private dependency reads stay separate:** OIDC covers publishing only. Jobs that install private dependencies still need read credentials in the install job, never in `execute`.

---

## Cargo (crates.io)

Set `CARGO_REGISTRY_TOKEN` as a repository secret and expose it only in `execute`:

```yaml
env:
  CARGO_REGISTRY_TOKEN: ${{ secrets.CARGO_REGISTRY_TOKEN }}
```

Cargo reads `CARGO_REGISTRY_TOKEN` directly; no `.cargo/credentials` file is needed. For a custom Cargo registry `[registries.<name>]`, expose `CARGO_REGISTRIES_<NAME>_TOKEN` (upper-cased, `-` as `_`) in `execute` and configure the registry URL in `.cargo/config.toml`.

---

## Python (PyPI)

Callisto uploads with `uv publish`, so a release machine needs `uv` on `PATH`. It hands the upload only `UV_PUBLISH_TOKEN`, or `UV_PUBLISH_USERNAME` and `UV_PUBLISH_PASSWORD`, plus the job's OIDC variables for trusted publishing. It reads no `TWINE_*` variables. A token wins over a username and password, which uv refuses beside it. uv ignores `~/.pypirc` and `REQUESTS_CA_BUNDLE`: a private index with its own CA needs `SSL_CERT_FILE` (or `UV_SYSTEM_CERTS=1` for the platform store) in the environment. Generated workflows and callisto-action map `PYPI_TOKEN` to `UV_PUBLISH_TOKEN` automatically. In a manual workflow or a local release, set it yourself:

```yaml
env:
  UV_PUBLISH_TOKEN: ${{ secrets.PYPI_TOKEN }}
```

The upload names each missing file and runs with `--no-config`, so a project's `[tool.uv]` settings cannot redirect it. It never skips a file the server already holds: a server that refuses the duplicate fails the release, and a rerun adopts a file only once the index shows the bytes Callisto built.

### Current Python support limits

Callisto supports static PEP 621 or Poetry versions with `python -m build` and `uv publish`:

- Co-located Cargo/Maturin projects fail discovery (`E007`), including Cargo-owned dynamic Python versions.
- Builds run in a temporary copy of the committed tree (with `.gitattributes` filters such as Git LFS applied), so `build/`, `*.egg-info`, and `dist/` never dirty the checkout. Builds cannot read untracked files, ignored files, or Git history (such as `setuptools-scm`).
- Builds set `SOURCE_DATE_EPOCH` to the release commit time, producing reproducible wheels for hatchling, poetry-core, uv_build, pdm-backend, and setuptools (sdists from setuptools and pdm-backend still vary).
- Generated workflows build Python distributions in a credential-free job (`build-python` or `package`) and seal their SHA-256 digests in the artifact manifest. If a manifest is present without sealing a planned Python publish, execution stops (`E306`) before building. If PyPI already holds a file under a sealed filename with different bytes, execution stops (`E307`). Local `callisto release` builds in a temporary directory with credentials withheld and matches previously uploaded files by name and (when served) digest.
- PyPI accepts new files for a release only for 14 days after the first upload; after that, cut a new version ([PyPI policy](https://blog.pypi.org/posts/2026-07-22-releases-now-reject-new-files-after-14-days/)).
- A package tagged by an older Callisto version with only some files uploaded is treated as released on rerun; upload missing files manually with `uv publish`.
- A configured `url` is the simple index Callisto reads and, unless `publish-url` is set, the upload endpoint for `uv publish`. Private indexes requiring read authentication or HTML-only simple responses are not yet supported.
- Dependencies in `[dependency-groups]`, Poetry groups, and legacy dev-dependency tables are not followed or rewritten on release.
- Snapshot versions (`0.0.0.dev0+<tag>.<sha>`) are refused by `callisto release` (`E169`).

---

## Manual workflows

If you write your own CI workflow calling `callisto release execute` directly instead of using `callisto init --workflow`, configure npm authentication in `execute` with one of two patterns:

### Pattern A: manual `.npmrc` via `NPM_TOKEN`

```yaml
- name: Authenticate with npm registry
  run: npm config set //registry.npmjs.org/:_authToken $NPM_TOKEN
  env:
    NPM_TOKEN: ${{ secrets.NPM_TOKEN }}

- run: callisto release execute --intent "$RUNNER_TEMP/release-intent/release-intent.json" --receipt "$RUNNER_TEMP/release-receipt.json" --orchestration-revision "$GITHUB_SHA"
```

### Pattern B: `actions/setup-node` with `registry-url`

```yaml
- uses: actions/setup-node@v4
  with:
    node-version: '20'
    registry-url: 'https://registry.npmjs.org'

- run: callisto release execute --intent "$RUNNER_TEMP/release-intent/release-intent.json" --receipt "$RUNNER_TEMP/release-receipt.json" --orchestration-revision "$GITHUB_SHA"
  env:
    NODE_AUTH_TOKEN: ${{ secrets.NPM_TOKEN }}
```

`NODE_AUTH_TOKEN` only authenticates npm when `registry-url` is set on `actions/setup-node` (which writes the `.npmrc` entry). Never pass registry tokens to `version-pr`, planning, build, or pack jobs.
