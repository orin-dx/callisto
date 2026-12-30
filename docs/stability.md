# Stability

What Callisto promises to keep working from 1.0, and what it does not. A breaking change to anything in the first table needs a major version.

## Stable

| Surface | The promise |
| --- | --- |
| The eight commands (`add`, `status`, `version`, `pre`, `snapshot`, `init`, `release`, `completions`) and their flags | A flag keeps its meaning; a new flag never changes what the command did without it. |
| `--dry-run` | Accepted by every command, before or after the command name. Commands that write write nothing under it; on read-only commands it does nothing; where it cannot apply (for example `release plan`) it is a usage error. |
| Exit codes | `0` success, `1` failure, `2` usage error: a bad or missing argument or flag, including values the command validates after parsing; the same value read from `callisto.toml`, a changeset or another file is a failure, not a usage error. `130` is a cancelled prompt: Esc or Ctrl-C at an interactive question (`add`, `init`) ended the command, and nothing was written. |
| `--format json` reports | Every report carries `schemaVersion`. Within a version a field is not removed, renamed or retyped; fields may be added. A shape change bumps the version. Release commands print the shared report version on stdout, not the version of a file they write. `release inspect` prints the intent, manifest or receipt unchanged: its own `schemaVersion`, no `command` or `dryRun`. `schema` prints JSON Schema documents, not reports. With `--format json` a failed command writes nothing to stdout and ends stderr with one JSON error document (`schemaVersion`, `command`, `dryRun`, `error` with `code`, `message`, `help`, `path`) and exits `1`, or `2` for a usage error; output from a tool the command ran may precede it. Argument-parsing errors (an unknown flag or a missing value) are the exception: they print clap's usage text and exit `2`. |
| `callisto.toml` | A key keeps its meaning. Unknown keys are an error, so a new key arrives in a minor release and never changes an existing file's behavior. |
| Changesets | The `.changeset/*.md` format and `pre.json` stay compatible with `@changesets/cli` 2.x and 3.x. A note's reserved `_` metadata mapping (3.1) is accepted and kept in archived notes; Callisto does not use it to render changelogs. `pre.json` is read in either shape and written back in the shape read: 2.x (`mode`, `tag`, `initialVersions`, `changesets`) or 3.x (`mode`, `tag`, with applied notes in `.changeset/pre/`). A cycle `callisto pre enter` starts uses the 2.x shape. The bare package name is the key unless another ecosystem has a package of that name, in which case the key is `ecosystem/name`. |
| Error codes | A code keeps naming the same condition and is never reused. New codes may appear. |
| Tag names | `{name}@{version}` by default, `ecosystem/name@{version}` once another ecosystem has a package of that name. Pin a name with `tag-template` if a stable tag matters to your tooling. |
| The GitHub Actions | The inputs of `callisto-action`, `setup-callisto`, and `callisto-validate`. Only the inputs and outputs documented as supported are promised; those marked Internal are not. The floating `v1` tag moves only on stable releases; pin a commit for a fixed version. |

## CI plumbing

The generated workflows use `release plan`, `release inspect`, `release execute`, `release artifact-manifest`, `release build-python`, `release pack-npm`, `release package-cargo`, `release-pr`, `matrix`, `compose-pr-body` and `schema`. They are hidden from `--help` and work only with the same Callisto version that generated them: the intent, decision, receipt and run envelope carry versions, and a reader rejects any other. Keep the action and the binary on one version, and regenerate with `callisto init` after an upgrade (`callisto init --workflow --stdout` prints the new workflow to diff against yours).

`release pending` also appears in `release --help` and the release workflow uses it. Its JSON output follows the report envelope, but its flags are not part of the 1.0 CLI promise.

## Not covered

- Text output, stderr, warnings and the wording of error messages.
- The library crates (`callisto-model`, `-manifests`, `-graph`). They are internal and version in lockstep with the CLI.
- The order of keys in JSON output, and timing or performance.
- Platforms without a published binary. Windows is not supported.
