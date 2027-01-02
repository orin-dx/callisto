---
callisto-cli: patch
---

**Clearer errors for an empty repository and unknown package names.** Each now says what is wrong and what to do next.

- `release` and `release --dry-run` in a repository with no commits tell you to commit first instead of showing a failed git command.
- An unknown package name with no close match lists the packages in your workspace.
- `version` no longer says there are no pending changesets when it skipped one that names an unknown package.
