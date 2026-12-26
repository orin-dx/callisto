---
callisto-cli: patch
---

**Batch Git and preflight operations for large workspaces.** `status`, `version`, release previews, checkpoint resume, and `release-pr commit-plan` now run in a fixed number of Git processes regardless of package count.

- Commit inference (`release-trigger = "auto"`) and release previews now batch multi-tag history and tree diffs instead of spawning one Git process per distinct tag commit.
- Preflight checks run once per `version` apply, deduplicate write probes by directory, and query ignored paths in one `git check-ignore` process.
- `release-pr commit-plan` and checkpoint resume now batch `git hash-object` and index checks, and clean-tree partial-run checks skip reading historical manifests.
