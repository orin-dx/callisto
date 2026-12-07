---
callisto-cli: patch
---

**Poetry constraints at the numeric limit no longer crash Callisto.** A caret, tilde or wildcard constraint whose upper bound would pass 18446744073709551615 is now kept as written and shown as an unsupported constraint instead of aborting `status` and `version`.
