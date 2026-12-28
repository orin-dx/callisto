---
callisto-cli: patch
---

**Linked-group prereleases and credential redaction fixes.** Releases in pre mode, PR links in changelogs, and command output that may carry tokens now behave correctly.

- Members of a `linked` group in pre mode now share one prerelease counter, so `version --emit-decision` no longer fails with a divergent group target.
- Changelog PR links count only changeset files directly in the changesets folder; `README.md` and files in subfolders are ignored.
- Python versions are written to the table that already holds `version` (`[project]`, Poetry or Flit).
- Child tools no longer inherit npm credential variables (`npm_config_*` tokens and passwords) unless they are npm tools that need them, and quoted `_authToken` values, `Basic` credentials and multi-line secrets are redacted from output.
- Git output that hit the capture limit is refused instead of being parsed as complete.
- A command that never reads its input no longer hangs `callisto` after it exits.
- PyPI upload files that are symlinks are refused.
