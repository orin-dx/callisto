---
callisto-cli: patch
---

**`callisto version` no longer hangs on a stuck lockfile refresh.** A package manager that never returns is stopped after 15 minutes with E025; changesets stay on disk, so rerun `callisto version` once it is fixed.
