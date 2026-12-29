---
callisto-cli: minor
---

**`[changelog] repository` sets where changelog links point.** Compare and pull request links can name a GitHub repository other than `origin` without affecting where releases go.

**Breaking:** `[release] forge-repository` is removed. It looked like it chose the release destination, but releases always went to `origin`'s GitHub repository. A `callisto.toml` that still sets it now fails to load with E325. Move the value to `[changelog] repository` if your links should point elsewhere, or delete it.
