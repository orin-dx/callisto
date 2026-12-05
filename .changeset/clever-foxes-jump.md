---
callisto-cli: patch
---

**A release asset whose file changed after verification is no longer uploaded.** The executing job re-hashes each GitHub release asset just before `gh release upload` and stops with the byte-mismatch error, instead of attaching the wrong bytes to the draft release and failing afterwards.
