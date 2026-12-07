---
callisto-cli: patch
---

**The release-PR action no longer deletes a `body.json` in your working directory.** It writes its GitHub request to a temporary file, so your file with that name is left untouched.
