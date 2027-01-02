---
callisto-cli: patch
---

**`release` and `release execute` report each operation as it finishes.** A person or CI log sees what is done, what was already there, and what a failed run left behind.

- One line per operation on stderr, such as `done: cargo/demo 1.2.0, publish to crates.io` or `already there: cargo/demo 1.2.0, create git tag`.
- A failed run ends with a count of what landed; rerunning adopts it.
- stdout and `--format json` output are unchanged.
