---
callisto-cli: patch
---

**Reject invalid package names during workspace discovery.** Workspace manifests declaring empty, flag-like (leading hyphen), leading-slash, or path-traversal package names now fail loudly with E209 instead of falling back to an unvalidated bare package ID, while valid PEP 503 PyPI names containing consecutive dots (`My..Lib`) parse and round-trip cleanly.
