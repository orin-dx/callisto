# 14. Per-ecosystem behaviour lives behind the existing seams

Status: Proposed

This extends ADR 4 (tools own auth) and ADR 12 (room for Go and NuGet); it reverses neither.

## Context

Callisto ships Cargo, npm and PyPI and keeps room for Go and .NET/NuGet (ADR 12, [REQ-DX-V1](../specs/REQ-DX-V1.md)). A survey of current `main` found about 150 `Ecosystem::` sites. Most are closed matches, but several defect classes came from per-ecosystem behaviour stated outside its owner:

- Fallbacks that would hand one ecosystem's behaviour to another if a new case reached them: the cascade defaulted an unrecognised manifest to npm (`unwrap_or`), and a `_` arm applied the PyPI distribution rules to everything not npm. Neither was reachable with today's ecosystems; #755 makes both explicit.
- Rules copied in several places: Cargo workspace-manifest discovery (three copies, #756) and the Python lockfile names (three copies, #757).
- Credentials built by hand per ecosystem: a PyPI token beside a username and password made every `uv publish` fail (#754).
- A shared helper that fixed the caller's error: `callisto init` reported `callisto version`'s error code for lockfile probes (#757).

## Decision

- **No new trait and no cross-crate adapter bundle.** Per-ecosystem behaviour stays behind the existing seams. `Manifest` (callisto-manifests, one implementation per format), `Versioning` (chosen by `VersionGrammar`, not ecosystem) and `RegistryEcosystem` (release time, chosen by `adapter_for`) have one implementation per case. `ProjectLocator` and `DependencyResolver` are workspace-wide, with one implementation each; their per-ecosystem branches are matches inside it, and a new ecosystem extends those matches. Per-ecosystem data (the lockfile refresh table) lives in one place next to its consumers.
- **`RegistryEcosystem` owns what differs at release time:** how long a new version may take to become visible, and the publisher's credentials, resolved into one typed auth choice per ecosystem so mutually exclusive credentials cannot both be produced. Packing moves behind it when a second packing shape needs it.
- **A child process is run for a role** (read, lock refresh, build, publish), and the credentials a child keeps follow its role, not its program name. `uv lock` and `uv publish` are the same program with different needs.
- **A site that decides per ecosystem is a `match` with no `_` arm**, so a new ecosystem fails to compile there. About 40 sites outside tests still decide with `==`, `matches!` or `if let` (for example the build, pack and package choice in `capability.rs`), and two `PublishTarget` field extractors keep a `_` arm; a new variant passes them silently. They become exhaustive matches when touched, and before a new ecosystem is added.
- **CI identity tokens are credentials of the publish role**, withheld from read, lock and build roles as registry tokens are. On GitLab the job names each `id_tokens` variable; consumers expect `NPM_ID_TOKEN` (npm) or `<NORMALIZED_AUDIENCE>_ID_TOKEN` (uv, through `ambient-id`, such as `PYPI_ID_TOKEN`), and CircleCI pre-fills `CIRCLE_OIDC_TOKEN`, `_V2` and `_V3`. Withholding by those names cannot catch a token the user names arbitrarily, so the docs name the expected variables. This is built when a second CI provider is supported. Today GitHub's `ACTIONS_ID_TOKEN_REQUEST_*` are withheld from build backends and from programs that do not own them, but npm-family children outside build and pack steps keep them (registry reads, lockfile refreshes and publish); the role argument closes that gap.
- **The central credential lists stay** (`SECRET_CREDENTIAL_ENV`, `RELEASE_CREDENTIALS`, `ACTION_SECRET_INPUTS`, `credentials_needed_by`) until the role argument lands; then they are re-measured against the recorded revisit bar.

## Constraints a new ecosystem must fit

Recorded so the seams leave room; none is built. Sources: [Go modules reference](https://go.dev/ref/mod), [NuGet versioning](https://learn.microsoft.com/en-us/nuget/concepts/package-versioning), [NuGet trusted publishing](https://learn.microsoft.com/en-us/nuget/nuget-org/trusted-publishing), [NuGet push](https://learn.microsoft.com/en-us/dotnet/core/tools/dotnet-nuget-push).

- Publication may be the tag itself (Go), and the adapter may impose the tag format (`<subdir>/vX.Y.Z`).
- Display and wire versions may differ (`1.2.0` against Go's `v1.2.0`; NuGet's normalized form), and comparison follows the grammar (NuGet has four parts and case-insensitive prerelease labels).
- The version may live outside the manifest (Go has none; .NET often in `Directory.Build.props`), and internal dependencies may resolve at pack time (NuGet project references).
- One release may be several files (`.nupkg` and `.snupkg`), each observed; identity is checked without comparing raw bytes where the registry re-signs uploads.
- Visibility may take an hour or more and benefit from an active warm-up request (Go proxy); a release may wait on a human promotion (NuGet staged publishing).
- Credentials never go on a command line, and some are minted just before push with a short lifetime (NuGet trusted publishing returns a one-hour key).
- A duplicate-version response means "verify the existing file", never "success".

## Options considered

- **One ecosystem bundle trait spanning manifests, versioning and registries:** inverts the crate layering (callisto-manifests and callisto-model would depend on release types) and is the public adapter framework [polyglot-v1](../architecture/polyglot-v1.md) rules out.
- **One central credential declaration table:** to match today's behaviour it needs a resolved-versus-inherited flag back, name patterns for `CARGO_REGISTRIES_*_TOKEN` and `npm_config_*`, and a repository-secret marker; it deletes about 30 lines net unless the npmrc handoff moves into Rust. It does not meet the bar the earlier credential decision recorded: unify only when the abstraction removes more complexity than it adds.
- **Leave per-ecosystem matches where they are:** the defects above came from exactly that.

## Enforcement

- Exhaustive matches without `_` arms on `Ecosystem`, `ManifestFormat`, `PublishTarget` and `VersionGrammar` (AGENTS.md rung 2); the `==`, `matches!` and `if let` sites and the two `PublishTarget` extractor arms above are the known gap, closed by review when touched.
- The auth choice is a type (rung 1); the role is a parameter callers cannot omit (rung 1).
- Adapter conformance: every `RegistryEcosystem` implementation runs the same behavioural cases against its local registry in `just test-real-tools`: publish once; a rerun adopts the published version; a different existing file fails closed; delayed visibility is waited out; a missing credential is classified as an auth failure.

## Revisit when

- A second CI provider is requested: build the identity-token withholding, and move the npmrc handoff and the `PYPI_TOKEN` alias from `run-release.sh` into Rust.
- A Go or NuGet fixture is supported: settle the open questions below with the real tool before building.

## Open questions

- Go's tag format: the adapter overrides `[release]` tag templates (ADR 11) for Go packages and rejects a configured template with an error and a fix.
- Go dependency order: a dependent's `go.sum` needs its dependency's hash. Keeping one release commit (ADRs 2 and 3) means computing that hash locally from the release commit instead of tagging in layers; whether `go mod tidy` and the proxy accept it is unproven.

## Public surface

- Moving the visibility window and publisher auth into `RegistryEcosystem`, and the role argument, change no command, flag, JSON key, error code or generated workflow.
- Identity-token withholding changes which environment variables reach build and lockfile steps on non-GitHub CI; it ships with a changeset.
- A Go tag-template rejection would add one error code.

## Sources

- Survey of per-ecosystem sites and credential lists, 2026-12-30; PRs #755, #756, #757.
- Token beside a password: PR #754.
- Credential-list decisions and their revisit bar: Brain `fact:b65973dfcf82326852acf283`.
- Identity tokens: [PyPI trusted publisher security model](https://docs.pypi.org/trusted-publishers/security-model/), [uv GitHub integration](https://docs.astral.sh/uv/guides/integration/github/), [npm trusted publishing](https://docs.npmjs.com/trusted-publishers/), [crates.io trusted publishing](https://crates.io/docs/trusted-publishing), [CircleCI OIDC tokens](https://circleci.com/docs/guides/permissions-authentication/openid-connect-tokens/), `ambient-id` source, `src/gitlab.rs` (used by uv).
- Owner decision on CI providers and the revisit trigger, 2026-12-30 (Reason not recorded beyond the conversation).
