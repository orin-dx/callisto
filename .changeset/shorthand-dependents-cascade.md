---
callisto-cli: minor
---

**Packages that depend through `workspace:*`, `workspace:^` or `workspace:~` are released when the dependency leaves that range.** Plans now match Changesets and the range pnpm writes at publish.

- The shorthand is read as the exact, caret or tilde range on the dependency's current version: a patch of a `workspace:*` dependency releases its dependents, a minor also releases `workspace:~` dependents, and a major releases all three.
- The ranges are left as written; pnpm resolves them when it publishes.
- Before, these dependents were never released by a dependency's bump, so their published manifests kept pointing at the old version.
