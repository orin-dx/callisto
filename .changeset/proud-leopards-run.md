---
callisto-cli: minor
---

**Hand-written changesets now parse exactly as Changesets parses them.** The frontmatter is read as YAML, so notes written by hand or by other tools bump the same packages under callisto and `changeset version`.

- Single-quoted names (`'@scope/pkg': minor`) are now applied; before, they named no package and the note was silently left unapplied.
- Trailing comments, quoted change types (`pkg: "patch"`), flow mappings (`{ a: patch, b: minor }`), text before the opening `---` and an empty summary are now accepted instead of failing with E210.

**Breaking:** Notes that Changesets itself refuses are now refused too. An unquoted name starting with `@` (`@scope/pkg: minor`) and a change type that is not lowercase (`pkg: Patch`) used to be accepted and now fail with E210. Quote the name (`"@scope/pkg": minor`) and write the change type in lowercase.
