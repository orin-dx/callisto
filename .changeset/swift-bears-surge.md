---
callisto-cli: minor
---

**The migration hints for two old config keys are gone.** `[[package-set]]` and `[release] forge-repository` are now reported as unknown keys (E325) like any other.

**Action:** if you upgrade from before they moved, rename `[[package-set]]` to `[[package]]`, and `forge-repository` to `[changelog] repository`.
