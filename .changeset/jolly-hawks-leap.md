---
callisto-cli: patch
---

**Harden release safety checks, changelog extraction, and npm packing.** Releases now catch stale dual-manifest versions, read BOM-prefixed npm tarballs, and extract release notes accurately.

- Dual-manifest packages now check every selected ecosystem against the published-version guard (`E320`) instead of only the primary ecosystem.
- Changelog section lookup ignores `##` headings inside fenced code blocks, handles UTF-8 BOM headers, and stops at adjacent headings without leaking older release notes.
- `release pack-npm` now reads UTF-8 BOM-prefixed `package.json` manifests inside packed tarballs instead of failing with `E306`.
