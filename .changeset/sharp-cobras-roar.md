---
callisto-cli: patch
---

**Callisto releases now carry `vX.Y.Z` tags, so Dependabot can update pinned Callisto actions.** Dependabot could not read `callisto@X.Y.Z` as a version and moved pins to an unreleased commit; generated workflows now write `# vX.Y.Z` after each pinned commit, and every release from this one on has an immutable `vX.Y.Z` tag on its release commit.

**Action:** in a workflow you already generated, change each `# callisto@X.Y.Z` comment after a Callisto action pin to `# vX.Y.Z`, or regenerate the workflow.
