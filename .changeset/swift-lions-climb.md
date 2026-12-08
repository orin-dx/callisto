---
callisto-cli: patch
---

**Tag templates are read as literal text.** A `tag-template` or `previous-tag-templates` entry such as `api{v2}@{version}` now reads the tags it made as the last release instead of missing them and proposing a spurious bump.

- A template may contain `]`, which Git allows in tag names; it no longer fails with E262.
