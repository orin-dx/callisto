---
callisto-cli: patch
---

**Tag templates with literal braces find their own tags.** A `tag-template` or `previous-tag-templates` entry such as `api{v2}@{version}` now reads the tags it made as the last release instead of missing them and proposing a spurious bump.
