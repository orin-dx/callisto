---
callisto-cli: minor
---

**Command output is easier to read.** Reports align in columns, with colour for package names, new versions, bump size and warnings.

- The version plan says why each package bumps: its changesets, its group, or the dependency that moved.
- Colour follows `NO_COLOR`, `FORCE_COLOR` and whether output is a terminal; layout is the same either way.
- `callisto init` ends with numbered next steps.

**Scripting:** text output is for people and its wording changed (boxed tables are gone, `[warning]` is now `warning:`). Use `--format json` in scripts.
