---
callisto-cli: patch
---

**A repository's Cargo config can no longer run a program against your registry token.** When Callisto hands `cargo` a registry token, it also selects Cargo's built-in `cargo:token` provider for that registry, so a `credential-provider` in `.cargo/config.toml` is not run. To use another provider while a token is set, export `CARGO_REGISTRY_CREDENTIAL_PROVIDER` (or `CARGO_REGISTRIES_<NAME>_CREDENTIAL_PROVIDER`).
