---
callisto-cli: minor
---

**Preview planned file edits with `callisto version --dry-run --diff`.** Inspect the exact manifest, changelog, `pre.json`, and changeset changes before applying them, without writing anything to disk.

- Run `callisto version --dry-run --diff` in text mode to print compact unified diffs (3 lines of context) for every file the plan edits, creates, or removes; ANSI colors follow `NO_COLOR` and TTY detection.
- Lockfile refreshes are omitted from the preview because lockfiles are regenerated only when applying.
- Passing `--diff` without `--dry-run` exits with status 2.
