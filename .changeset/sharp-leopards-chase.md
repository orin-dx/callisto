---
callisto-cli: patch
---

**Generated release workflows publish a release commit wherever it lands in a push.** A merged release PR followed by another commit in the same push, as a merge queue can batch it, now publishes instead of being skipped for good.

- The workflow asks `callisto release pending` for the oldest merged release that did not finish, so a release that failed or was skipped is picked up again on the next push.
- Workflow runs now go one at a time, so two runs never publish the same release.

**Action:** regenerate your release workflow to get this: delete `.github/workflows/callisto-release.yml` and run `callisto init --workflow`.
