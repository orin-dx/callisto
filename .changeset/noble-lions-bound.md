---
callisto-cli: minor
---

**One `schemaVersion` on release stdout**: every `release` command now prints the shared report version on stdout, and `callisto schema` describes what they really print.

- `callisto schema --type release-pending` prints the JSON Schema of `callisto --format json release pending`, the output release workflows read.
- `callisto schema --type release-receipt` now describes the stdout of a `release` or `release execute` run that publishes, including `command` and `dryRun`, rather than the `--receipt` file.

**Breaking:** `release plan`, `release execute`, `release artifact-manifest`, a publishing `release` and the `release --dry-run` intent output printed their file format's version as `schemaVersion` on stdout; they now print `schemaVersion: 1`. Files they write (`--out`, `--receipt`) are unchanged. A script that compared stdout `schemaVersion` to the file version should read the file, or expect 1. `callisto schema --type release-receipt` no longer validates the `--receipt` file: it requires the stdout keys `command` and `dryRun`.
