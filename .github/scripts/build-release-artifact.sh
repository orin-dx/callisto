#!/usr/bin/env bash
# Build declared Callisto product artifacts of one kind, from CALLISTO_RELEASE_ARTIFACTS, a JSON array of {"target",
# "asset"}. Only platform compilation and archive layout live here; Callisto owns release planning, artifact identity,
# provenance verification, and publication.
set -euo pipefail

: "${CALLISTO_RELEASE_ARTIFACT_KIND:?must name cli or cross}"
: "${CALLISTO_RELEASE_ARTIFACTS:?must list each target and its expected release asset as JSON}"
: "${CALLISTO_RELEASE_SOURCE_ROOT:?must name the checked-out source root}"
: "${CALLISTO_RELEASE_ARTIFACT_DIR:?must name an output directory}"

kind="$CALLISTO_RELEASE_ARTIFACT_KIND"
source_root="$CALLISTO_RELEASE_SOURCE_ROOT"
artifact_dir="$CALLISTO_RELEASE_ARTIFACT_DIR"
# The release job builds a second checkout, so it points cli builds at the target directory its cache restores.
output_root="$source_root/target"
if [[ "$kind" == cli ]]; then
  output_root="${CALLISTO_RELEASE_TARGET_DIR:-$output_root}"
fi

# -e fails an empty list, so a job never succeeds having built nothing.
pairs=$(jq -er '.[] | "\(.target) \(.asset)"' <<< "$CALLISTO_RELEASE_ARTIFACTS")

# Every pair is checked before anything builds.
targets=()
assets=()
while read -r target asset; do
  case "$kind:$target:$asset" in
    cli:aarch64-apple-darwin:callisto-aarch64-apple-darwin.tar.gz | \
    cli:x86_64-apple-darwin:callisto-x86_64-apple-darwin.tar.gz | \
    cli:x86_64-unknown-linux-gnu:callisto-x86_64-unknown-linux-gnu.tar.gz | \
    cli:aarch64-unknown-linux-gnu:callisto-aarch64-unknown-linux-gnu.tar.gz | \
    cross:x86_64-unknown-linux-musl:callisto-x86_64-unknown-linux-musl.tar.gz)
      ;;
    *)
      printf 'unsupported Callisto release artifact: kind=%s target=%s asset=%s\n' \
        "$kind" "$target" "$asset" >&2
      exit 1
      ;;
  esac
  targets+=("$target")
  assets+=("$asset")
done <<< "$pairs"

mkdir -p "$artifact_dir"
rustup target add "${targets[@]}"

case "$kind" in
  cli)
    # One cargo invocation builds every target and compiles the host build scripts and proc macros once.
    target_args=()
    for target in "${targets[@]}"; do
      target_args+=(--target "$target")
    done
    (cd "$source_root" && CARGO_TARGET_DIR="$output_root" cargo build --locked --release -p callisto-cli "${target_args[@]}")
    ;;
  cross)
    cargo install cross --locked --version 0.2.5
    for target in "${targets[@]}"; do
      (cd "$source_root" && cross build --locked --release -p callisto-cli --target "$target")
    done
    ;;
esac

for i in "${!targets[@]}"; do
  tar -C "$output_root/${targets[$i]}/release" -czf "$artifact_dir/${assets[$i]}" callisto
done
