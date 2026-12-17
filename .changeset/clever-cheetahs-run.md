---
callisto-cli: patch
---

**Package names with an unsupported ecosystem prefix are rejected as unqualified.** `go/foo`, `maven/foo` and similar now fail with E317 wherever `callisto.toml`, `add --package` or `matrix --package` needs an `<ecosystem>/<name>`, instead of a later "package not found" (E102).

- Only `cargo/`, `npm/` and `pypi/` are ecosystem prefixes.
