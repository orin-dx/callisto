---
callisto-cli: patch
---

**Fixed legacy Flit publishability, PEP 621 dynamic-version safety, and symlinked manifest discovery:** Legacy `[tool.flit.metadata]` packages are now recognized as publishable to PyPI, `write_version` refuses to inject a static `[project].version` alongside `dynamic = ["version"]`, and workspace discovery rejects symlinked canonical manifest files at read time.
