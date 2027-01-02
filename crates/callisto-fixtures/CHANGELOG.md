# callisto-fixtures

## 0.26.0

_2027-01-02_

### Minor Changes

- Released together with the `workspace` fixed group.

### Patch Changes

- Dependency updates
  - `callisto-model` → `0.26.0`

## 0.25.1

_2027-01-01_

- Released together with the `workspace` fixed group.

## 0.25.0

_2026-12-31_

### Minor Changes

- Released together with the `workspace` fixed group.

### Patch Changes

- Dependency updates
  - `callisto-model` → `0.25.0`

## 0.24.0

_2026-12-29_

### Minor Changes

- Released together with the `workspace` fixed group.

### Patch Changes

- Dependency updates
  - `callisto-model` → `0.24.0`

## 0.23.0

_2026-12-16_

### Minor Changes

- Released together with the `workspace` fixed group.

### Patch Changes

- Dependency updates
  - `callisto-model` → `0.23.0`

## 0.22.0

_2026-11-21_

### Minor Changes

- Released together with the `workspace` fixed group.

### Patch Changes

- Dependency updates
  - `callisto-model` → `0.22.0`

## 0.21.1

_2026-11-16_

- Released together with the `workspace` fixed group.

## 0.21.0

_2026-11-15_

### Minor Changes

- Released together with the `workspace` fixed group.

### Patch Changes

- Dependency updates
  - `callisto-model` → `0.21.0`

## 0.20.0

_2026-11-12_

- Released together with the `workspace` fixed group.

## 0.19.0

_2026-11-10_

- Released together with the `workspace` fixed group.

## 0.18.0

- Released together with the `workspace` fixed group.

## 0.17.0

- Released together with the `workspace` fixed group.

## 0.16.0

- Released together with the `workspace` fixed group.

## 0.15.0

- Released together with the `workspace` fixed group.

## 0.14.2

- Released together with the `workspace` fixed group.

## 0.14.1

- Released together with the `workspace` fixed group.

## 0.14.0

- Released together with the `workspace` fixed group.

## 0.13.0

- Released together with the `workspace` fixed group.

## 0.12.0

- Released together with the `workspace` fixed group.

## 0.11.0

- Released together with the `workspace` fixed group.

## 0.10.3

- Released together with the `workspace` fixed group.

## 0.10.2

- Released together with the `workspace` fixed group.

## 0.10.1

- Released together with the `workspace` fixed group.

## 0.10.0

- Released together with the `workspace` fixed group.

## 0.9.0

- Released together with the `workspace` fixed group.

## 0.8.0

- Released together with the `workspace` fixed group.

## 0.7.2

- Released together with the `workspace` fixed group.

## 0.7.1

- Released together with the `workspace` fixed group.

## 0.7.0

- **Report registry-publish propagation lag with its own error, wire up missing `[lints]` tables**
  
  `dispatch_registry`'s npm publish-succeeded-but-registry-not-yet-consistent branch used to return `GraphError::ReleaseIntentStale`, whose help text ("no release operation was authorized") is false at that call site -- an operation *was* authorized and did run; the real cause is registry propagation lag. It now returns a new `GraphError::RegistryPublishUnconfirmed { package, version }` (E157) with accurate help text. The check itself (`Ecosystem::Npm` + `PublishOutcome::Published` + registry not yet showing the version) is unchanged; only the error reported when it fires changed. Extracted the check into `require_registry_confirmation` for direct unit coverage.
  
  `callisto-fixtures` and `callisto-moon` were missing the `[lints]` table every other crate in the workspace has, so `unsafe_code = "forbid"` and the shared clippy lint set were silently never enforced on them. `callisto-fixtures` had zero latent violations. `callisto-moon`'s `tests/moon_wasm_sandbox.rs` legitimately mutates process-wide env vars (`WARPGATE_PLUGINS_DIR`, `PATH`) under `Once`/mutex-serialized, individually SAFETY-commented `unsafe` blocks for test isolation -- `forbid` cannot be locally overridden by any in-source attribute at any nesting depth, so `callisto-moon`'s `[lints.rust]` duplicates the workspace's rust-lint table with `unsafe_code` downgraded to `"deny"` (still fails by default; a local `#[allow(unsafe_code)]` permits exactly these four reviewed sites), while `[lints.clippy]` duplicates the workspace's clippy table unchanged (Cargo's `workspace = true` inherits a `[lints]` table wholesale or not at all -- no per-tool-group partial inheritance).
- Released together with the `workspace` fixed group.

## 0.6.0

- Released together with the `workspace` fixed group.

## 0.5.0

- Released together with the `workspace` fixed group.

## 0.4.1

- Released together with the `workspace` fixed group.

## 0.4.0

- Released together with the `workspace` fixed group.

## 0.2.1

### Patch Changes

- Release update

