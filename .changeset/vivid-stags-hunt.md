---
callisto-cli: patch
---

**`callisto version` refreshes `poetry.lock` with Poetry 2.** It now runs `poetry lock`, which keeps your locked dependency versions, instead of the `--no-update` flag Poetry 2 removed, so the version run no longer fails with E208 after bumping manifests.

**Action:** Upgrade to Poetry 2 or later if a `poetry.lock` is refreshed. With Poetry 1, `callisto version` stops with E021 before changing any file, because Poetry 1's `poetry lock` would update locked dependencies. Pass `--no-refresh-lockfiles` to skip the refresh instead.
