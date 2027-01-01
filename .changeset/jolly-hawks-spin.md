---
callisto-cli: minor
---

**Two JSON keys are renamed before 1.0.** Each now says what it holds.

**Breaking:** `callisto --format json release pending` lists unfinished releases under `commits` (was `pending`), and each entry of `lockfileRefreshResults` in `callisto --format json version` names the lockfile as `path` (was `filename`). Update any script that reads the old keys. The `pending` count in `status` is unchanged.

**Action:** When you move a generated release workflow to this version, regenerate it or change `.pending[0].source` to `.commits[0].source` in the same commit that changes the pinned Callisto version. A workflow left with the old query finds nothing to release and does not fail.
