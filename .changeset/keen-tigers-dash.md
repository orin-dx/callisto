---
callisto-cli: minor
---

**JSON diagnostics say `errorUnderStrict` instead of `escalatedBy`.** A script can now tell which warnings `--strict` turns into errors without reading the key as proof that `--strict` was passed.

**Breaking:** diagnostics in `--format json` output carried `"escalatedBy": "strict"`, with or without `--strict`. They now carry `"errorUnderStrict": true`, omitted when false. Replace reads of `escalatedBy` with `errorUnderStrict`.
