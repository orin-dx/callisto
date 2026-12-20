---
callisto-cli: patch
---

**Honored Cargo `publish = ["<registry>"]` arrays:** Callisto now reads named registries from `[package] publish` (including `publish.workspace = true`) instead of treating every publishable crate as `crates-io`, routing `cargo info` and `cargo publish` to the declared registry once configured under `[registries]` and failing with `E330` when unconfigured.
