---
callisto-cli: patch
---

**Python versions with a post segment and a pre-release or dev segment are now prereleases.** Versions such as `1.2.3.post1.dev1` and `1.2.3rc1.post1` are finalized by `callisto pre exit` and marked as prereleases on GitHub releases, and finalizing never moves a version backwards.
