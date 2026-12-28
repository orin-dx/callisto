---
callisto-cli: minor
---

**Changelog entries now link to the pull request that added each changeset.** Under the default `grouped` changelog layout, each changeset bullet appends its PR link directly to the headline so readers can jump straight to the change.

- Links render as `([#N](https://github.com/<owner>/<repo>/pull/N))` when a GitHub repository is known (from `[release] forge-repository` or `origin`), or `(#N)` when no repository is configured.
- Multi-line summaries keep the link on the first line, leaving continuation bullets and `**Breaking:**` paragraphs untouched.
- The `flat` changelog layout stays unchanged.
