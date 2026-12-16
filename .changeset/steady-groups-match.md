---
callisto-cli: minor
---

**Fixed groups, linked groups and prerelease numbers now version exactly as Changesets does.** A repository moving from Changesets gets the same versions from `callisto version`.

- A fixed group whose members are at different versions, tagged or not, releases every member at the highest member version bumped. It no longer stops with E106.
- E106, E205 and E206 are retired: none of them can occur any more.
- `callisto init` still does not translate a Changesets `linked` key: write a `[[linked-group]]` with the same members by hand.

**Breaking:** In pre mode the prerelease number used to restart at 0 whenever the release part changed (1.0.1-next.0, then 1.1.0-next.0). It now runs on through the whole pre cycle, as in Changesets (1.0.1-next.0, then 1.1.0-next.1). A repository in the middle of a pre cycle continues from its current number on the next `callisto version` instead of restarting at 0. Nothing needs to be done unless a script expects the number to restart.

**Breaking:** A linked group used to release every member whenever any member released. It now releases only the members that have changes, each at the group's highest version bumped by their highest severity; members with nothing to release keep their version, as in Changesets. Run `callisto version --dry-run` to see which members a release now includes.
