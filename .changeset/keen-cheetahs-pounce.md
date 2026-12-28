---
callisto-cli: patch
---

**Faster release previews and safer lockfile refreshes.** `callisto version`, `release pending` and local releases do less repeated work, and lockfile refreshes no longer run install scripts.

- A Cargo root that is both a package and a workspace is now rewritten in one write, so an interrupted `version` cannot leave it half-updated.
- `release pending` and partial-run checks read the files they need in batches instead of once per package.
- `callisto version` runs `pnpm` and `bun` lockfile refreshes with `--ignore-scripts`.
