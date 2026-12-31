---
callisto-cli: patch
---

**Output from registries and package managers can no longer control your terminal or CI log.** Callisto strips terminal control sequences (colours are kept) and breaks `::command::` and `##[command]` lines in the tool output it shows.
