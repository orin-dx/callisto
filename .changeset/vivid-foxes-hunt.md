---
callisto-cli: patch
---

**Generated release workflows keep credentials away from setup tools.** Workflows from `callisto init --workflow` and the `callisto-action` now install tools before any credentialed checkout and skip steps a release does not need.

- `callisto-action` installs the prebuilt Callisto binary only: it no longer sets up Rust or restores and saves a shared Cargo cache.
- The `execute` job installs Callisto and `twine` before the checkout that keeps Git credentials, and installs `twine` only when the release publishes a Python package.
- The release PR job now sets up `uv`, Poetry or PDM when a Python workspace keeps that lockfile, so `callisto version` can refresh it.
- The matrix workflow downloads binaries, Python and npm artifacts into separate folders and fails on a file name collision instead of overwriting.
- `callisto init --artifact-target` refuses a target triple Callisto cannot schedule.

**Action:** to pick up the new workflow, keep a copy of `.github/workflows/callisto-release.yml`, delete it, run `callisto init --workflow`, and re-apply your own changes from the copy.
