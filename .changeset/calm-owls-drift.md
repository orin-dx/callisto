---
callisto-cli: patch
---

**`setup-callisto` no longer installs Rust when it downloads Callisto.** Release jobs that only need the binary start faster, and the publishing job no longer restores a Cargo cache that a build job saved.

- A Rust toolchain and the shared Cargo cache are set up only for `source: local`, which builds Callisto from source.
