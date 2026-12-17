---
callisto-cli: patch
---

**Release plans no longer record a trust profile.** The field only ever held `gitCommit`, so the plan file is smaller and carries one less value to check.

**Breaking:** `release execute` and `release artifact-manifest` refuse a plan written by an earlier Callisto with E215. Run `release plan` again with this version.
