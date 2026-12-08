---
callisto-cli: patch
---

**The generated release workflow reliably detects a release commit.** Its check no longer depends on a `grep` pipeline that can fail spuriously under `pipefail`, and it still finds the decision file when the job runs from a subdirectory. To pick it up, delete `.github/workflows/callisto-release.yml` and run `callisto init --workflow`.
