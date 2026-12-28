---
callisto-cli: minor
---

**Smoother Changesets v2/v3 migration in `init`, `pre enter`, and `callisto-validate`.** Workspaces migrating from Changesets carry over `linked` groups automatically, keep `pre.json` formatting when resuming, and can enforce changesets on pull requests through the validate action.

- `callisto init` now translates `.changeset/config.json` `linked` groups into `[[linked-group]]` entries (`linked-<n>`) with the same glob expansion and hold-back warnings as `fixed`, strips a leading UTF-8 BOM on `.changeset/config.json`, holds back any `linked` group overlapping a `fixed` group, and drops both under `--versioning fixed` with clear warnings.
- `.github/actions/callisto-validate` now accepts an optional `since` input (for example `since: origin/main`) to run `callisto status --check --since <ref>` and fail pull requests with uncovered package changes.
- Resuming an exited `.changeset/pre.json` with `callisto pre enter <tag>` now preserves its UTF-8 BOM, line endings, indentation, and Changesets v3 minimal shape.
