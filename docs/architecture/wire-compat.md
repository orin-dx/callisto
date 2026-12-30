# Release wire compatibility

Before 1.0, each Callisto build reads only the file versions it writes. A file written by another build is refused with the error below; the table names the command that writes it again. Nothing is migrated. Behavior: [`docs/specs/release.json`](../specs/release.json). Release types: [`release.md`](release.md).

## Files

| File | Where it lives | Written by | A file from another build |
| --- | --- | --- | --- |
| `ReleaseDecisionV1` | `.callisto/release-decision.json`; embedded in every intent | `callisto version --emit-decision` | Reading the committed file fails with E166, naming the version found; re-run the release-PR workflow so the release PR's decision is written again. Inside an intent it fails with E236; re-run `release plan`. A release commit an older build merged is released with that build. |
| `ReleaseInputSnapshotV1` | inside an intent only | `release plan` | Fails with E295; re-run `release plan`. |
| `ReleaseIntentV1` | `release plan --out`; the input of `release execute` and `release artifact-manifest` | `release plan` | Fails with E215 before any output file is written or provider is touched; re-run `release plan`. |
| `ArtifactManifestV1` | `release artifact-manifest --out` | `release artifact-manifest` | Refused with E136 when validated against the intent; re-run `release artifact-manifest`. |
| Version preview | `version --emit-preview` | `callisto version --emit-preview` | `compose-pr-body --preview` fails with E238; re-run `callisto version --emit-preview`. |
| `ReleaseRunEnvelopeV1` | inside a receipt only | `release execute` | Fails to decode with an `UnsupportedSchema` error that has no diagnostic code. |
| `version` checkpoint | the commit at `refs/worktree/callisto/checkpoint/version`; its message carries `Callisto-Head`, `Callisto-Tags` and `Callisto-Version` trailers | `callisto version` | A different `Callisto-Version` refuses the resume with E340. |
| `ReleaseReceiptV1` | `release --receipt`, `release execute --receipt`; also the JSON stdout of both | `release`, `release execute` | Fails to decode with an `UnsupportedSchema` error that has no diagnostic code. |
| Release-PR files (`ReleasePrSnapshotV2`, `ReleasePrDecisionV2`, `ReleasePrConfigV1`, `ReleasePrCommitPlanV1`) | passed between `release-pr` steps | `release-pr decide`, `release-pr commit-plan`, the release-PR action | The config, snapshot and decision fail with E155; the commit plan fails with a plain message that has no code. |

- The decision digest covers the sorted entries (package, target version, reasons) and the count and sorted list of consumed changesets. A consumed-changeset list that is not sorted and free of duplicates fails to decode. The digest is verified on every read.
- A receipt is written only when every operation ended `published` or `alreadySatisfied`; a failed run leaves none.
- A state file left by another build is ignored, not read or migrated.
- Two readers take a decision from any build, since neither authorizes a release: `release pending` reads only a committed decision's packages to tell whether its release finished, and decodes the full decision only for a release it reports unfinished; `release inspect --input` prints a decision as untyped JSON.

## Readers outside the model crate

- Shell and `jq` readers carry no version gate and depend on shape: the release workflow reads `.artifactSlots` from the intent, the generated workflows read `.operations[].id.package` and `.operations[].id.role.kind` (and the build-matrix `.artifactSlots[]`), and `run-release.sh` reads the receipt's outcome paths.
- `release-pr` snapshots are built by `create-or-update-release-pr.sh` with a hard-coded `schemaVersion`, while the action's `version` input can pin another binary.
- The standalone JSON stdout of `release` and `release execute` flattens the receipt and carries its schema version; the nothing-to-release report is a separate shape.

## Known gaps

- The receipt's version does not track its nested types: the envelope and the operation role vocabulary changed while the receipt's version stayed the same.
- No production code decodes a receipt or an envelope from bytes. Their decode gates and the receipt schema are exercised by tests only.
- `callisto schema --type release-receipt` and `--type release-pending` are the only published release schemas; both describe stdout, not files, and their `schemaVersion` is an unconstrained integer. `callisto schema --type snapshot` is the `snapshot` command's report, not `ReleaseInputSnapshotV1`.
- The digest transcript version is one constant shared by the decision, snapshot, intent and registry-binding digests.
- The generated consumer workflow passes the intent and manifest between jobs without a checksum or comparison step, which this repository's own release workflow has.
