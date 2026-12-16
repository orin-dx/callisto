---
callisto-cli: patch
---

**Python builds no longer dirty the checkout.** A setuptools package's `build/` and `*.egg-info` no longer fail the next release step with E267.

- The sdist and wheel are built in a temporary copy of the committed tree, with your `.gitattributes` filters such as Git LFS applied.
- A build cannot read untracked or ignored files, or the Git history.
