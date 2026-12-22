---
callisto-cli: patch
---

**One error code for an invalid release run envelope:** `callisto release` and `callisto release execute` now both report E178 when the orchestration revision or artifact manifest does not match the intent; E234 is retired.
