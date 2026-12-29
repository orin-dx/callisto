---
callisto-cli: patch
---

**Callisto releases now carry `vX.Y.Z` tags, so Dependabot can update pinned Callisto actions.** Dependabot could not read `callisto@X.Y.Z` as a version and moved pins to an unreleased commit; generated workflows now write `# vX.Y.Z` after each pinned commit, and every release from this one on has an immutable `vX.Y.Z` tag on its release commit.

- `setup-callisto` steps no longer pass `version:`: the action installs the release its pinned commit belongs to, so a Dependabot bump moves every step to the new release together.

**Action:** in a workflow you already generated, change each `# callisto@X.Y.Z` comment after a Callisto action pin to `# vX.Y.Z` and delete the `with: {version: callisto@X.Y.Z}` lines under `setup-callisto`, or regenerate the workflow (`callisto init --workflow --stdout` prints it).
