---
callisto-cli: minor
---

**Generated release workflows build both macOS targets in one job on the Intel macOS runner.** macOS release builds use one job on GitHub's `macos-15-intel` pool, avoiding the arm64 queue cancellations and taking one slot of a plan's macOS job limit.

- The `build` job builds a package's Apple targets in one macOS job; other targets keep one job each.
- The `plan` job fails if the grouped jobs miss a target, repeat one, or reuse an artifact name.
- `callisto matrix` now reports `hostRunner: "macos-15-intel"` for `aarch64-apple-darwin` and `x86_64-apple-darwin`, so update any script that matches `macos-latest`.

**Action:** to pick up the new workflow, keep a copy of `.github/workflows/callisto-release.yml`, delete it, run `callisto init --workflow`, and re-apply your own changes from the copy.
