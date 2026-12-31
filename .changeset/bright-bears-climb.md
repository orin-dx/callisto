---
callisto-cli: patch
---

**npm reads and lockfile refreshes no longer see the job's OIDC token.** Only the publish command receives `ACTIONS_ID_TOKEN_REQUEST_TOKEN` and `ACTIONS_ID_TOKEN_REQUEST_URL`, so trusted publishing and provenance work as before. npm tokens and config still reach every npm command that needs them.
