---
callisto-cli: minor
---

**Commands and flags are tidied before 1.0.** Several options did nothing or duplicated another, and now either work or are gone.

**Breaking:** `callisto status --strict` and `--since` now exit 1 when they report an error, without `--check`. Drop them from a job that must not fail.

**Breaking:** `version --diff --format json` is a usage error; the flag printed nothing there.

**Breaking:** `version --allow-empty-changesets`, `release inspect` and `help` are removed. Set `[validation] allow-empty-changesets = true`, read the JSON file directly, and use `--help`.

**Breaking:** `schema --type release-receipt` is now `schema --type release`, and `--type changeset` is removed. `release-pr verify` no longer prints `ok`: its exit status says whether the decision verified.
