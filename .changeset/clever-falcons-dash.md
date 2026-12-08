---
callisto-cli: patch
---

**Changesets 3.1 notes with `_` metadata are read.** A note that carries the reserved `_:` metadata mapping now bumps its packages instead of failing to parse; the metadata is kept when the note is archived but is not used in changelogs.
