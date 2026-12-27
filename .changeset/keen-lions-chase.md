---
callisto-cli: patch
---

**Fix dependency range rewriting and linked-group peer escalation.** Upper-bound specs, short Cargo bounds, inline-table Cargo workspaces, and linked-group peer escalations in prerelease mode now behave consistently.

- Upper-bound-only `<`, `<=`, and `>` Cargo and npm ranges are no longer narrowed during floor raises or silently lifted past their cap; out-of-range targets now report `E319`.
- Compound Cargo ranges with 1- or 2-component upper bounds such as `>=1.0.0, <2.0` or `>=1.0, <2` now rewrite cleanly instead of failing.
- Inline-table `workspace = { ... }` and `workspace.package` tables in root `Cargo.toml` files now update without error.
- Linked and fixed groups in prerelease or pre-exit mode now propagate escalated severities to peer dependents even when a member's target version does not change.
