---
callisto-cli: patch
---

**Crate packaging no longer exposes Cargo registry tokens to build scripts:** `callisto release package-cargo` fetches dependencies with your registry tokens, then packages offline with every `CARGO_REGISTRY_TOKEN` and `CARGO_REGISTRIES_<NAME>_TOKEN` withheld, so build scripts and proc macros cannot read them.

- Crates that depend on a private registry requiring authentication still package: the fetch step uses the token.
