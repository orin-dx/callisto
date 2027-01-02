---
callisto-cli: patch
---

**Release PRs for different base branches no longer overwrite each other.** A release-PR action run for a branch other than the default one now opens its own PR.

- The default branch keeps `callisto/version-packages`. Any other base uses `callisto/version-packages-for/<branch>`.
- **Upgrading**: if you already run the action only for a non-default branch, close the open PR on `callisto/version-packages`; the next run opens one on the new branch.
- Generated workflows still run on the default branch only.
