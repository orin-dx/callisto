---
callisto-cli: minor
---

**PyPI publishing runs `uv publish`.** Releases upload Python distributions with uv instead of twine, and generated workflows install a pinned uv through a SHA-pinned `astral-sh/setup-uv`.

- Each upload still names only the files the index lacks and never skips a file the server already holds; Callisto adopts a file only when the index shows the bytes it built.
- Callisto hands the upload only `UV_PUBLISH_TOKEN`, or `UV_PUBLISH_USERNAME` and `UV_PUBLISH_PASSWORD`, plus the job's OIDC variables. The `PYPI_TOKEN` secret and action input are unchanged.

**Breaking:** PyPI publishing ran `twine upload` and read `TWINE_USERNAME` and `TWINE_PASSWORD`; it now runs `uv publish` and ignores every `TWINE_*` variable. A local release now needs `uv` on `PATH`. Set `UV_PUBLISH_TOKEN` (or `UV_PUBLISH_USERNAME` and `UV_PUBLISH_PASSWORD`) where you set the twine variables; a token wins if both are set. uv does not read `~/.pypirc` or `REQUESTS_CA_BUNDLE`: for a private index with its own CA, set `SSL_CERT_FILE` (or `UV_SYSTEM_CERTS=1`).

**Action:** Regenerate your release workflow if it publishes to PyPI: `callisto init --workflow --stdout` prints one that installs uv instead of twine.
