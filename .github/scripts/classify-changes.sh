#!/usr/bin/env bash
# Writes code=false only when a pull request or merge group changes nothing but changesets and Markdown, so the heavy
# jobs can skip. Every other event writes code=true.
# Writes warm=false only for a push that leaves the dependency cache key alone (no toolchain, dependency or CI workflow
# change), so no runner is taken to save a cache that already exists. Workspace version bumps do not change the key.
set -euo pipefail

# Succeeds when the diff touches the pathspecs; --no-renames reports a moved file's old path too.
touches() {
  local status=0
  git diff --quiet --no-renames "${BASE}" HEAD -- "$@" || status=$?
  case "${status}" in
    0) return 1 ;;
    1) return 0 ;;
    *) exit "${status}" ;;
  esac
}

code=true
case "${EVENT}" in
  pull_request | merge_group)
    if ! touches . ':(exclude).changeset/' ':(exclude)*.md'; then
      code=false
    fi
    ;;
esac
# Changed manifest, lockfile and toolchain lines, less the version lines a release rewrites.
dependency_lines() {
  git diff -U0 --no-renames "${BASE}" HEAD -- Cargo.lock '*Cargo.toml' rust-toolchain.toml |
    grep -E '^[+-]([^+-]|$)' | grep -vE '^[+-]version = |path = '
}

warm=true
# A first or force push names no usable base, so it warms.
if [[ "${EVENT}" == push ]] && git cat-file -e "${BASE}^{commit}" 2>/dev/null; then
  if ! touches .github/workflows/callisto-ci.yml && [[ -z "$(dependency_lines)" ]]; then
    warm=false
  fi
fi

echo "code=${code}" >>"${GITHUB_OUTPUT}"
echo "warm=${warm}" >>"${GITHUB_OUTPUT}"
