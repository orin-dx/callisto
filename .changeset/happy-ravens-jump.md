---
callisto-cli: patch
---

**A prerelease baseline stays with the package that recorded it after the package gains a manifest in another ecosystem.** `version` no longer drops the baseline or fails with E245 when unrelated packages share its old name.
