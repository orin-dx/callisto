---
callisto-cli: patch
---

**Report complete diagnostics in `status`, `snapshot`, and release previews.** Commands no longer hide or abort on recoverable diagnostics.

- `callisto status` now reports an `UnknownPackage` diagnostic instead of aborting with `E102` when a v3 prerelease exit archive references a removed package.
- `callisto snapshot` now surfaces dependency-rewrite diagnostics (such as `catalog:` warnings) in its text and JSON output.
- Release previews no longer hide changed but unreleased siblings in a linked group when another member of the group releases.
