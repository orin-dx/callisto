---
callisto-cli: minor
---

**`init --product-package` takes an `ecosystem/name` id.** It now names packages the same way every other package argument does.

**Breaking:** `init --product-package` accepted a bare name such as `tool`. It now fails with `E317` (`E316` for `cargo:tool`) and exits 2. Write `cargo/tool`. The interactive product question still takes a row number or a bare name only one package has.
