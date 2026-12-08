---
callisto-cli: patch
---

**Faster commit inference for many auto packages.** `version` and `status` now read history once for all `release-trigger = "auto"` packages that share a last release, instead of once per package.
