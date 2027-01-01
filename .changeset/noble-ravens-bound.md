---
callisto-cli: minor
---

**`callisto matrix` output is smaller.** It now lists only what a build workflow uses to plan its jobs.

**Breaking:** `callisto matrix` no longer prints `runtimeVersions`, `platformTargets.*.source`, or the `platform`, `arch` and `abi` of each target. It also no longer reads `engines.node` or `requires-python`, so a wrong type there no longer fails the command. Scripts that read these keys should use `kind` for the declaring field, `triple` for the platform, and read runtime ranges from `package.json` or `pyproject.toml`. Generated workflows need no change.
