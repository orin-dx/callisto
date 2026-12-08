---
callisto-cli: patch
---

**`release pending` judges each release by its own config.** Adding `github-release`, publishing a package that was `publish-to = ["none"]`, or changing a tag template no longer reopens releases that already finished, and removing a target no longer hides a GitHub release an older release still owes.
