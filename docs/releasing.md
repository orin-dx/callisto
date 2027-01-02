# Releasing

How a Callisto-managed release moves from changeset to published package, plus CI setup, supported build targets, and emergency recovery.

For registry credential setup (npm, crates.io, PyPI), see [`publishing.md`](publishing.md).

---

## Generated workflows

`callisto init --workflow` (or answering yes to its prompt) writes `.github/workflows/callisto-release.yml`; in a workspace that already has `callisto.toml` it writes only the workflow and never overwrites an existing file. To compare yours with the current template, diff it against the printed one: `callisto init --workflow --stdout | diff .github/workflows/callisto-release.yml -`. Keep that filename for generated artifact releases. This repository's [release workflow](../.github/workflows/callisto-release.yml) is a worked example.

- **Simple shape** (no artifact slots or napi platform packages): `version-pr` maintains the Release PR. On each default-branch push, `package` (no secrets) asks [`callisto release pending`](#finding-releases-that-did-not-finish) for the oldest unfinished merged release, plans it from its commit, builds Python distributions and packs npm tarballs, and hands them to `execute`, which publishes those exact files. On a release push, `version-pr` waits for `execute` so the next Release PR is built from the new tags.
- **Build-matrix shape** (artifact slots or napi platform packages): adds matrix build and attestation jobs before `execute` while keeping registry secrets isolated to `execute`.
- Maturin builds, and platform packages without `napi.targets`, get no generated workflow.

Generated build boundaries:

- Cargo `bin` targets can ship as GitHub release assets (`cargo build --release --locked`). npm `bin` and Python `[project.scripts]` are registry releases, not binary artifact products (`E304`).
- Co-located Cargo/Maturin manifests fail discovery (`E007`).
- Custom artifact builders (such as `cdylib` or non-Cargo binaries) need `--no-workflow` and a manual workflow that fills every configured artifact slot.
- An addon crate outside the napi package directory needs a unique `cdylib` crate whose lib name matches `napi.binaryName` (`E204`), and generated `.node` files must be gitignored.
- npm lifecycle hooks split at packing: `prepack` and `prepare` run in the credential-free pack job; `prepublishOnly`, `publish`, and `postpublish` do not run because `execute` runs `npm publish <tarball> --ignore-scripts`.

### Repository settings

- **Branch protection:** Merging to the default branch authorizes publication. Require pull requests and reviews (**GitHub -> Settings -> Rules**); `CODEOWNERS` alone does not enforce review.
- **Release PR permission:** Turn on **Allow GitHub Actions to create and approve pull requests** (**GitHub -> Settings -> Actions -> General**) so `version-pr` can open and update the Release PR.
- **Required status checks on the Release PR:** GitHub does not start workflows for PRs created or updated with `GITHUB_TOKEN`. If your branch rule requires status checks, pass a GitHub App token or fine-grained PAT to `version-pr`'s `github_token` input.
- **Pinning actions:** Pin Callisto actions by commit SHA with the version in a comment (`uses: orin-dx/callisto/.github/actions/callisto-action@<sha> # v1.0.0`); every release also has an immutable `vX.Y.Z` tag, so Dependabot can update the pin, and 1.x releases move the `@v1` floating tag.

### Supported build targets and runners

Targets recognized by generated build-matrix workflows (`[release] targets` and `napi.targets`). A package's Apple targets build in one job on one Intel macOS runner; every other target has its own job:

| Target triple | GitHub runner | Cross-compiled |
| --- | --- | --- |
| `aarch64-apple-darwin` | `macos-15-intel` | No |
| `x86_64-apple-darwin` | `macos-15-intel` | No |
| `x86_64-unknown-linux-gnu` | `ubuntu-latest` | No |
| `x86_64-unknown-linux-musl` | `ubuntu-latest` | Yes |
| `aarch64-unknown-linux-gnu` | `ubuntu-latest` | Yes |
| `aarch64-unknown-linux-musl` | `ubuntu-latest` | Yes |
| `armv7-unknown-linux-gnueabihf` | `ubuntu-latest` | Yes |
| `riscv64gc-unknown-linux-gnu` | `ubuntu-latest` | Yes |
| `powerpc64le-unknown-linux-gnu` | `ubuntu-latest` | Yes |
| `s390x-unknown-linux-gnu` | `ubuntu-latest` | Yes |
| `x86_64-pc-windows-msvc` | `windows-latest` | No |
| `i686-pc-windows-msvc` | `windows-latest` | No |
| `aarch64-pc-windows-msvc` | `windows-latest` | No |
| `x86_64-unknown-freebsd` | `ubuntu-latest` | Yes |
| `aarch64-linux-android` | `ubuntu-latest` | Yes |
| `armv7-linux-androideabi` | `ubuntu-latest` | Yes |
| `wasm32-wasip1` | `ubuntu-latest` | No |
| `wasm32-unknown-unknown` | `ubuntu-latest` | No |

---

## Release PR and approval

The generated workflow keeps one Release PR current on every push to the default branch. Merging it authorizes publication; Callisto adds no separate approval gate.

During a prerelease cycle (`callisto pre enter <tag>`), each new changeset (or conventional commit for `release-trigger = "auto"`) updates the Release PR for the next prerelease. After `callisto pre exit`, the Release PR cuts the stable release.

Only `execute` receives registry secrets or an OIDC publish token. Keep `CARGO_REGISTRY_TOKEN`, `NPM_TOKEN`, and `PYPI_TOKEN` out of workflow-level `env`, planning, build, pack, and attestation jobs. See the [action inputs](../.github/actions/callisto-action/action.yml).

## PR pre-flight verification

Add [`.github/actions/callisto-validate/action.yml`](../.github/actions/callisto-validate/action.yml) to your pull request workflow to run `callisto status --check` and `callisto release --dry-run`, plus write a workspace status summary. Set `fetch-depth: 0` whenever you pass `since: origin/main` so Git can compute the merge base:

```yaml
name: Callisto Validate
on:
  pull_request:

jobs:
  validate:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 0
      # Pin the commit SHA of the Callisto release you use, with its tag in a comment.
      - uses: orin-dx/callisto/.github/actions/callisto-validate@<sha> # vX.Y.Z
        with:
          since: origin/main
```

- Without `since`, the action checks config health, package discovery, and changeset syntax.
- With `since: origin/main`, it fails if the PR modifies any package not named in a pending changeset (use severity `none` for non-releasing changes).

---

## Local release: `callisto release`

`callisto release` selects packages without a tag for their current version, publishes to registries, pushes tags, and creates GitHub releases from `HEAD` on any branch.

- `callisto release --dry-run` previews the plan with no side effects, even on a dirty worktree or without a hosted `origin` remote. Real releases require a clean worktree and a hosted `origin` (`https://`, `ssh://git@`, or `git@host:owner/repo` without embedded credentials).
- `--package <ecosystem/name>` (repeatable) restricts the run to named unreleased packages, all distributions of each, and every member of their fixed or linked groups. Any unreleased workspace dependency must be selected too (`E169`).
- The workspace must sit at the Git repository root (`E170`).
- Prints `Nothing to release.` and exits 0 when every package is already tagged.
- `--receipt <file>` writes a receipt only when every selected operation succeeds.
- Workspaces with binary artifact slots or napi platform packages must release through CI (`E239`); `--dry-run` still previews them locally.

If a local release tags a version and fails before pushing or finishing GitHub work, re-running `callisto release` at the same commit adopts completed effects and finishes the rest. Note that `Nothing to release.` does not verify completion for a tag pointing at an older commit; CI releases retain the original package roster from the merged Release PR.

---

## Recovery

### Emergency recovery runbook

| Symptom / Error | Exact action |
| --- | --- |
| Transient network, rate-limit, or auth failure (`E163`, `E164`, `E176`) | Fix the expired/missing secret or wait out the outage, then click **Re-run failed jobs** in GitHub Actions (or re-run `callisto release` locally). Already-landed publishes, tags, and releases are adopted automatically. |
| `E157`: published version not yet visible on registry | Wait a few minutes for registry index propagation, then click **Re-run failed jobs**. If this recurs, raise `confirm-timeout` under `[registries.<name>]` in `callisto.toml` and keep the job's `timeout-minutes` higher. |
| `E165`: stale Release PR merged | Nothing was published. Revert only the merge's release payload (version bumps, changelog entries, lockfiles, and `.callisto/release-decision.json`) while **keeping** `.changeset/*.md` files intact, and merge that revert PR to `main`. The next push rebuilds a fresh Release PR. |
| `E167`: remote tag or GitHub release asset conflict | For a mismatched binary asset on a draft/existing release, delete the mismatched asset (`gh release delete-asset "<tag>" "<asset>" --yes`) and click **Re-run failed jobs**. For a tag pointing at the wrong commit, reconcile or delete the conflicting tag before rerunning. |
| `E180`: `GITHUB_TOKEN` refused tag push (workflows changed since release commit) | Push every annotated tag of the release from a non-App credential (local PAT or deploy key): `git tag -a "<tag>" -m "Release <tag>" <sha> && git push origin "<tag>"`, then click **Re-run failed jobs** (or push a commit to `main`). |
| `E320`: local release sees published version, but package files moved | Check out the version commit named in the error (`git checkout --detach <sha>`) and run `callisto release` to adopt the published version and tag that commit. If no commit is named, check out the published commit or tag it by hand. |
| Interrupted local `callisto version` (`E208`, `E340`, `E121`) | Fix the underlying failure (such as lockfile refresh) and re-run `callisto version` to resume from its checkpoint. If inputs changed and resume refuses (`E340`), delete the checkpoint (`git update-ref -d refs/worktree/callisto/checkpoint/version`), then inspect `git diff` / `git diff --cached` and either finish removing consumed changesets (`git rm`) or restore files to `HEAD`. |
| Abandon an unfinishable CI release | Revert its release payload including `.callisto/release-decision.json` on the default branch (removing the decision withdraws earlier unfinished releases), or push its missing tags manually if you already finished publishing by hand. |

### Release identity and retry behavior

Every CI release run tracks two revisions:

- **Orchestration revision:** the current workflow and Callisto CLI coordinating the run.
- **Release-source revision:** the merged Release PR commit whose exact versions are being released.

On every push to the default branch, the generated workflow runs `callisto release pending` to find the oldest unfinished merged release and plans from that commit's verified `.callisto/release-decision.json`. Recovery never reruns old workflow files or invents a new version.

To retry a failed CI release, click **Re-run failed jobs** in GitHub Actions, or push another commit to the default branch so `callisto release pending` picks up the oldest unfinished release. Runs execute one at a time; a failed release blocks the next Release PR refresh until it finishes or is abandoned. Finish an older unpublished release before merging a newer Release PR.

Callisto waits for each published version to appear on its registry before tagging or announcing: up to 6 minutes for npm and PyPI, 2 minutes for Cargo (configurable via `confirm-timeout`). npm packages publish back to back and confirm together.

### Finding releases that did not finish

`callisto release pending` lists merged release commits whose release did not finish, oldest first, with what is missing:

```sh
callisto release pending                    # human-readable list
callisto --format json release pending      # machine-readable JSON
callisto release pending --from <sha>       # skip an older release that cannot finish
```

`callisto schema --type release-pending` prints the JSON Schema of the JSON output.

### A stale Release PR

Callisto rebuilds the Release PR on every push to the default branch. Wait for the latest Release workflow run to finish before merging; if `main` moves while a rebuild is running, Callisto marks the PR a draft for the next run.

If a stale Release PR merges anyway, commit verification stops with `E165` before publishing anything, and every subsequent push retries it until reverted. To clean it up without losing pending changesets:

```sh
git checkout -b fix/revert-stale-release origin/main
git revert --no-commit <stale-merge-sha> -m 1
# Restore .changeset/ if the revert would drop pending changesets you still want
git checkout origin/main -- .changeset/
git commit -m "chore: revert stale release payload"
```

Open and merge that PR; the next push rebuilds the Release PR cleanly.

### A hotfix merged back early

Release a hotfix before merging it back. If it was merged first, the merge counts as an unreleased release and fails with `E165`. Do not revert it. Check out the hotfix commit and run `callisto release`; once its tags exist, `release pending` no longer lists the merge.

### Recovering an older release

When recovering a release commit that is no longer the branch tip:

- **`E180` (workflow-guard tag push):** GitHub rejects a `GITHUB_TOKEN` tag push when the tagged commit's `.github/workflows/` differs from every branch tip. Push every tag as an annotated tag yourself, then click **Re-run failed jobs** (or push a commit to the default branch):

  ```sh
  SHA=<release-source-sha>
  git tag -a "<tag>" -m "Release <tag>" "$SHA"
  git push origin "<tag>"
  ```

- **`E167` (rebuilt binary asset differs):** If a rebuilt archive is not byte-identical to an asset already attached to a draft or existing GitHub release, delete the mismatched asset and click **Re-run failed jobs**:

  ```sh
  gh release delete-asset "<release-tag>" "<asset>" --yes
  ```

### Publication checks

Callisto inspects each registry, remote Git tag, and GitHub release before acting. Exact matches are adopted; conflicts (`E167`) or indeterminate observations (`E176`) stop the run. A green workflow alone is not proof of publication — inspect the receipt and registries when verifying an incident.

GitHub releases start as drafts and are published only after every declared asset is uploaded and verified.

---

## Platform-package publish order

`callisto release execute` follows the package dependency DAG rather than a fixed Cargo -> npm -> PyPI sequence. For napi-rs packages, all platform-specific npm packages publish before their owner package whose `optionalDependencies` pin them.

- **If a platform package fails:** the owner package is never attempted, so users never see broken `optionalDependencies`. Fix the cause and re-run to adopt landed publishes.
- **If an unreleased dependency or platform package is omitted from `--package`:** planning stops with `E169` before anything publishes.

For a package with both Cargo and npm distributions, one registry can still lag briefly behind its shared tag or GitHub release.
