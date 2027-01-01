---
callisto-cli: patch
---

**Commands start faster in large repositories.** Finding packages now lists directories on several threads and no longer checks each file twice; on a generated repository of 220,000 files that step fell from 1.1s to 0.16s on macOS.
