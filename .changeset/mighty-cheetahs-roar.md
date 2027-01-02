---
callisto-cli: patch
---

**`version` no longer loses a change when its next version is already tagged.** It now stops with E207 before writing anything, naming each taken tag, for example after a hotfix released from another branch was not merged back.

**Action:** merge the branch that released that version, or commit the tagged version to the manifest, then run `version` again.
