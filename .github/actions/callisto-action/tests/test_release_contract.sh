#!/usr/bin/env bash
# Black-box coverage of mode validation and the release-mode script, with a stubbed `callisto` and no live runner.
set -euo pipefail

action_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
mode_script="$action_dir/scripts/validate-mode.sh"
release_script="$action_dir/scripts/run-release.sh"

fail=0

# --- validate-mode.sh: accepted values and rejection ---
for mode in version-pr release execute; do
  if ! INPUT_MODE="$mode" bash "$mode_script" > /dev/null 2>&1; then
    echo "FAIL: mode '$mode' must be accepted"
    fail=1
  fi
done
echo 'PASS: validate-mode accepts version-pr, release and execute'

set +e
invalid_output=$(INPUT_MODE=bogus bash "$mode_script" 2>&1)
invalid_rc=$?
set -e
if [[ "$invalid_rc" == 0 ]] \
  || [[ "$invalid_output" != *"'version-pr', 'release' or 'execute'"* ]] \
  || [[ "$invalid_output" != *"'bogus'"* ]]; then
  echo "FAIL: an invalid mode must fail naming the accepted values: $invalid_output"
  fail=1
else
  echo 'PASS: validate-mode rejects an unsupported mode, naming the accepted values'
fi

# Runs run-release.sh against a stubbed `callisto` that prints $1 to stdout
# and, when --receipt PATH is given, also writes $1 to PATH.
run_release() {
  local receipt_json="$1" workdir output_file rc
  workdir="$(mktemp -d "${TMPDIR:-/tmp}/callisto.XXXXXX")"
  [[ -n "$workdir" && -d "$workdir" ]] || { echo "mktemp -d failed" >&2; exit 1; }
  output_file="$(mktemp "${TMPDIR:-/tmp}/callisto.XXXXXX")"
  cat > "$workdir/callisto" <<STUB
#!/usr/bin/env bash
prev=''
out=''
for a in "\$@"; do
  [[ "\$prev" == '--receipt' ]] && out="\$a"
  prev="\$a"
done
printf '%s' '$receipt_json'
[[ -n "\$out" ]] && printf '%s' '$receipt_json' > "\$out"
STUB
  chmod +x "$workdir/callisto"
  set +e
  PATH="$workdir:$PATH" INPUT_CWD=. GITHUB_OUTPUT="$output_file" bash "$release_script" > /dev/null 2>&1
  rc=$?
  set -e
  cat "$output_file"
  rm -rf "$workdir" "$output_file"
  return "$rc"
}

# Nothing to release keeps the fixed false/[] values.
output="$(run_release '{"nothingToRelease":true}')"
if [[ "$output" != *'published=false'* ]] || [[ "$output" != *'publishedPackages=[]'* ]]; then
  echo "FAIL: nothing-to-release must keep published=false/publishedPackages=[]: $output"
  fail=1
else
  echo 'PASS: run-release keeps published=false/publishedPackages=[] when nothing to release'
fi

# A receipt with published registry/platform outcomes fills both
# outputs; a published `tag` outcome and an `alreadySatisfied` one are excluded.
receipt='{"outcomes":[
  {"operation":{"package":"cargo/app","role":{"kind":"registryPublish"},"version":"1.0.0"},"outcome":{"kind":"published"}},
  {"operation":{"package":"cargo/lib","role":{"kind":"registryPublish"},"version":"1.0.0"},"outcome":{"kind":"alreadySatisfied"}},
  {"operation":{"package":"cargo/app","role":{"kind":"tag"},"version":"1.0.0"},"outcome":{"kind":"published"}}
]}'
output="$(run_release "$receipt")"
if [[ "$output" != *'published=true'* ]] || [[ "$output" != *'publishedPackages=["cargo/app"]'* ]]; then
  echo "FAIL: a published registry outcome must fill published/publishedPackages: $output"
  fail=1
else
  echo 'PASS: run-release fills published/publishedPackages from published registry/platform outcomes only'
fi

# The action passes publisher inputs to Callisto without mapping native tool auth process-wide.
auth_dir="$(mktemp -d "${TMPDIR:-/tmp}/callisto.XXXXXX")"
[[ -n "$auth_dir" && -d "$auth_dir" ]] || { echo "mktemp -d failed" >&2; exit 1; }
auth_home="$auth_dir/home"
auth_runner_temp="$auth_dir/runner-temp"
auth_bin="$auth_dir/bin"
mkdir -p "$auth_home" "$auth_runner_temp" "$auth_bin"
printf 'legacy=true\n//registry.example/:_authToken=${NPM_TOKEN}\n' > "$auth_home/.npmrc"
cat > "$auth_bin/callisto" <<'STUB'
#!/usr/bin/env bash
[[ "${NPM_TOKEN:-}" == 'secret-npm-value' && -z "${PYPI_TOKEN:-}" ]] || exit 21
[[ "${UV_PUBLISH_TOKEN:-}" == 'secret-pypi-value' ]] || exit 25
[[ -z "${NPM_CONFIG_USERCONFIG:-}" && -z "${NPM_CONFIG_TOKEN:-}" ]] || exit 26
[[ "$(stat -c '%a' "$CALLISTO_PUBLISH_NPM_CONFIG" 2>/dev/null || stat -f '%Lp' "$CALLISTO_PUBLISH_NPM_CONFIG")" == 600 ]] || exit 22
grep -Fxq 'legacy=true' "$CALLISTO_PUBLISH_NPM_CONFIG" || exit 23
grep -Fxq '//registry.example/:_authToken=${NPM_TOKEN}' "$CALLISTO_PUBLISH_NPM_CONFIG" || exit 30
grep -Fxq '//registry.npmjs.org/:_authToken=${NPM_TOKEN}' "$CALLISTO_PUBLISH_NPM_CONFIG" || exit 24
printf '%s' "$CALLISTO_PUBLISH_NPM_CONFIG" > "$AUTH_CONFIG_CAPTURE"
printf '%s' '{"outcomes":[]}'
prev=''
for a in "$@"; do
  [[ "$prev" == '--receipt' ]] && printf '%s' '{"outcomes":[]}' > "$a"
  prev="$a"
done
STUB
chmod +x "$auth_bin/callisto"
auth_output="$auth_dir/github-output"
if ! PATH="$auth_bin:$PATH" HOME="$auth_home" RUNNER_TEMP="$auth_runner_temp" \
  AUTH_CONFIG_CAPTURE="$auth_dir/auth-config-path" INPUT_CWD=. GITHUB_OUTPUT="$auth_output" \
  NPM_TOKEN=secret-npm-value PYPI_TOKEN=secret-pypi-value bash "$release_script" > /dev/null 2>&1; then
  echo 'FAIL: run-release must pass unmapped publisher inputs to Callisto'
  fail=1
else
  auth_config="$(<"$auth_dir/auth-config-path")"
  if [[ -e "$auth_config" ]] || [[ "$(<"$auth_home/.npmrc")" != $'legacy=true\n//registry.example/:_authToken=${NPM_TOKEN}' ]]; then
    echo 'FAIL: run-release must remove its temporary npm config and preserve the user config'
    fail=1
  else
    echo 'PASS: run-release prepares publisher inputs and removes temporary npm config'
  fi
fi

# A Bun workspace must not cause NPM_CONFIG_TOKEN to be set on the whole release process.
bun_workspace="$auth_dir/bun-workspace"
mkdir -p "$bun_workspace"
: > "$bun_workspace/bun.lock"
if ! PATH="$auth_bin:$PATH" HOME="$auth_home" RUNNER_TEMP="$auth_runner_temp" \
  AUTH_CONFIG_CAPTURE="$auth_dir/bun-auth-config-path" INPUT_CWD="$bun_workspace" GITHUB_OUTPUT="$auth_output" \
  NPM_TOKEN=secret-npm-value PYPI_TOKEN=secret-pypi-value TEST_BUN_PUBLISH=true \
  bash "$release_script" > /dev/null 2>&1; then
  echo 'FAIL: run-release must leave Bun token mapping to publisher dispatch'
  fail=1
else
  echo 'PASS: run-release leaves Bun token mapping to publisher dispatch'
fi
rm -rf "$auth_dir"

# mode execute runs `release execute` on the handoff directory, passing the manifest only when the handoff has one.
exec_dir="$(mktemp -d "${TMPDIR:-/tmp}/callisto.XXXXXX")"
[[ -n "$exec_dir" && -d "$exec_dir" ]] || { echo "mktemp -d failed" >&2; exit 1; }
mkdir -p "$exec_dir/bin" "$exec_dir/handoff" "$exec_dir/runner-temp"
: > "$exec_dir/handoff/release-intent.json"
cat > "$exec_dir/bin/callisto" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >> "$EXEC_CAPTURE"
prev=''
for a in "$@"; do
  [[ "$prev" == '--receipt' ]] && printf '%s' '{"outcomes":[{"operation":{"package":"npm/app","role":{"kind":"registryPublish"},"version":"1.0.0"},"outcome":{"kind":"published"}}]}' > "$a"
  prev="$a"
done
STUB
chmod +x "$exec_dir/bin/callisto"
run_execute() {
  PATH="$exec_dir/bin:$PATH" RUNNER_TEMP="$exec_dir/runner-temp" EXEC_CAPTURE="$exec_dir/capture" \
    INPUT_MODE=execute INPUT_HANDOFF="$exec_dir/handoff" INPUT_CWD=. GITHUB_SHA=abc123 \
    GITHUB_OUTPUT="$exec_dir/github-output" bash "$release_script" > /dev/null 2>&1
}
if ! run_execute; then
  echo 'FAIL: mode execute must run release execute on the handoff directory'
  fail=1
else
  captured="$(<"$exec_dir/capture")"
  if [[ "$captured" != "release execute --intent $exec_dir/handoff/release-intent.json --receipt "* ]] \
    || [[ "$captured" == *'--artifact-manifest'* ]] \
    || [[ "$(<"$exec_dir/github-output")" != *'publishedPackages=["npm/app"]'* ]]; then
    echo "FAIL: mode execute without a manifest must pass only the intent, receipt and revision: $captured"
    fail=1
  else
    : > "$exec_dir/handoff/release-manifest.json"
    : > "$exec_dir/capture"
    run_execute
    if [[ "$(<"$exec_dir/capture")" != *"--artifact-manifest $exec_dir/handoff/release-manifest.json --artifact-dir $exec_dir/handoff"* ]]; then
      echo 'FAIL: mode execute must pass a sealed manifest and the handoff as the artifact directory'
      fail=1
    else
      echo 'PASS: mode execute runs release execute on the handoff and fills the outputs'
    fi
  fi
fi
if INPUT_MODE=execute INPUT_HANDOFF='' INPUT_CWD=. PATH="$exec_dir/bin:$PATH" GITHUB_OUTPUT="$exec_dir/github-output" \
  RUNNER_TEMP="$exec_dir/runner-temp" bash "$release_script" > /dev/null 2>&1; then
  echo 'FAIL: mode execute without a handoff must fail'
  fail=1
else
  echo 'PASS: mode execute without a handoff fails'
fi
rm -rf "$exec_dir"

exit "$fail"
