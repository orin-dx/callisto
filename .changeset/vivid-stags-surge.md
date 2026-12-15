---
callisto-cli: patch
---

**Release checks run before merge, not only at `callisto release`.** A crate missing what crates.io requires, or a `product-package` that is not in the workspace, now fails where you can still fix it.

- The release PR body, `release plan` in CI and the `init` preview stop with E323 for a first crates.io release with no `description` or `license`, naming every missing field.
- `status --check`, `version` and every other command fail with E197 when `[release] product-package` names no package in the workspace.
- `init` writes the config even when the release it previews would fail, and reports the error as a `release-blocked` warning, in `--format json` too.
- `release plan --package` on a package with no publish target now says so (E169), as `release --package` does.
