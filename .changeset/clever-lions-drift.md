---
callisto-cli: patch
---

**An archived changeset naming a removed package exits 1, not 2.** Scripts can tell a workspace file to fix from a mistyped `--package`, which still exits 2; the JSON error now carries the changeset's `path`.
