---
callisto-cli: patch
---

**Parallel publishes on macOS no longer fail with a pipe error.** A registry command could fail with "a descendant process still holds its output pipes open" when another publish started at the same moment; Callisto now starts child processes one at a time, which closes the gap.
