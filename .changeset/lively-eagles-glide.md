---
callisto-cli: patch
---

**Withheld named Cargo registry tokens during crate packaging:** `callisto release package-cargo` now strips `CARGO_REGISTRIES_<NAME>_TOKEN` variables alongside `CARGO_REGISTRY_TOKEN` so crate build scripts and proc macros cannot read private registry tokens.
