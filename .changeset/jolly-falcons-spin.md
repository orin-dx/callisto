---
callisto-cli: patch
---

**`callisto release pending` now checks GitHub releases without a `[release]` table.** A package with `github-release` in `publish-to` whose tag exists but whose GitHub release is missing, a draft or unreadable is listed as unfinished, so the release workflow reruns it instead of treating it as done.
