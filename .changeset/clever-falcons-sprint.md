---
callisto-cli: patch
---

**The validate and release actions no longer fail on a fresh runner that lacks your Rust toolchain.** Parallel `cargo` calls could each try to install it and fail with `the 'cargo' binary ... is not applicable`; the actions now install it once first.
