---
callisto-cli: patch
---

**Detect nested npm, pnpm, and Bun workspaces for `workspace:` dependencies.** Monorepos with a JavaScript workspace nested under a Cargo or Python root, or rooted by `bun.lock` / `bun.lockb`, now resolve and rewrite `workspace:` ranges instead of treating them as opaque strings.
