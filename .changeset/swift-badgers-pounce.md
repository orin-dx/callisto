---
callisto-cli: patch
---

**A release warns when a version it adopts is not the build it expected.** When a rerun finds an npm or crates.io version already published, Callisto compares its contents and prints a warning if they differ; the release still continues.
