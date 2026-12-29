---
callisto-cli: patch
---

**Clearer `--strict`, a printable release workflow and a version hint on unknown config keys.**

- **`--strict` fails on release-breaking warnings:** its help now says it escalates only the warnings that would break a release (those with `escalatedBy` in JSON), not every warning. A napi platform package missing from its owner's `optionalDependencies`, which would publish as a package of its own, is now one of them.
- **`callisto init --workflow --stdout`:** prints the generated release workflow instead of writing it, even when the file exists, so you can diff yours against the current template: `callisto init --workflow --stdout | diff .github/workflows/callisto-release.yml -`.
- **Unknown config keys (E325) name your Callisto version:** a key added in a newer release needs that release, so the help now says which version you are running.
