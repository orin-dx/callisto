#!/usr/bin/env bash
# Runs callisto-action's composite steps as action.yml wires them (inputs, `if`, env, run, outputs) against fake
# callisto, gh and git, so a step that skips its script, or drops an input on the way, fails here.
# Usage: test_action_steps.sh [action.yml]
set -euo pipefail
action="${1:-$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/action.yml}"
exec python3 - "$action" <<'PY'
import json, os, re, shutil, subprocess, sys, tempfile

ACTION = os.path.abspath(sys.argv[1])
ACTION_DIR = os.path.dirname(ACTION)
EXPR = re.compile(r"\$\{\{\s*(.*?)\s*\}\}")


def load(path):
    if shutil.which("yq"):
        out = subprocess.run(["yq", "-o=json", ".", path], check=True, capture_output=True, text=True).stdout
        return json.loads(out)
    try:
        import yaml
    except ImportError:
        sys.exit("this test needs yq or python3 PyYAML")
    with open(path) as f:
        return yaml.safe_load(f)


# The expression subset action.yml uses; anything else stops the test rather than being guessed.
def term(text, ctx):
    text = text.strip()
    if m := re.fullmatch(r"'([^']*)'", text):
        return m.group(1)
    if m := re.fullmatch(r"(.+?)\s*==\s*(.+)", text):
        return term(m.group(1), ctx) == term(m.group(2), ctx)
    parts = text.split(".")
    if parts[0] == "inputs" and len(parts) == 2:
        return ctx["inputs"][parts[1]]
    if parts[0] == "github" and len(parts) == 2 and parts[1] in ctx["github"]:
        return ctx["github"][parts[1]]
    if parts[0] == "steps" and len(parts) == 4 and parts[2] == "outputs":
        return ctx["steps"].get(parts[1], {}).get(parts[3], "")
    raise ValueError(f"unsupported expression in {ACTION}: {text}")


def evaluate(expr, ctx):
    value = ""
    for alternative in expr.split("||"):
        value = term(alternative, ctx)
        if value not in ("", False):
            return value
    return value


def interpolate(text, ctx):
    return EXPR.sub(lambda m: str(evaluate(m.group(1), ctx)), str(text))


def run_action(inputs, env):
    meta = load(ACTION)
    unknown = set(inputs) - set(meta["inputs"])
    if unknown:
        raise ValueError(f"inputs not declared in {ACTION}: {sorted(unknown)}")
    values = {name: str(spec.get("default", "")) for name, spec in meta["inputs"].items()}
    values.update(inputs)
    ctx = {"inputs": values, "github": {"token": "fake-token", "action_path": ACTION_DIR, "action_ref": ""}, "steps": {}}
    for step in meta["runs"]["steps"]:
        condition = step.get("if")
        if condition is not None and evaluate(EXPR.sub(r"\1", str(condition)), ctx) in ("", False):
            continue
        if "uses" in step:
            raise ValueError(f"step {step.get('name')} uses {step['uses']}; run with setup_callisto: 'false'")
        with tempfile.NamedTemporaryFile("r", dir=env["RUNNER_TEMP"]) as out:
            step_env = dict(env, GITHUB_ACTION_PATH=ACTION_DIR, GITHUB_OUTPUT=out.name)
            step_env.update({k: interpolate(v, ctx) for k, v in (step.get("env") or {}).items()})
            # GitHub's bash shell: bash --noprofile --norc -eo pipefail {0}
            code = subprocess.run(["bash", "--noprofile", "--norc", "-eo", "pipefail", "-c", interpolate(step["run"], ctx)], env=step_env).returncode
            if code:
                return code, {}
            if "id" in step:
                ctx["steps"][step["id"]] = dict(line.split("=", 1) for line in out.read().splitlines() if "=" in line)
    return 0, {name: interpolate(spec["value"], ctx) for name, spec in meta["outputs"].items()}


FAKE_CALLISTO = r"""#!/usr/bin/env bash
printf '%s\n' "$*" >> "$CAPTURE"
if [[ " $* " == *' release-pr decide '* ]]; then
  printf '%s\n' '{"schemaVersion":2,"action":{"kind":"noop","reason":{"kind":"noPendingChangesets"}}}'
  exit 0
fi
receipt='{"outcomes":[{"operation":{"package":"cargo/app","role":{"kind":"registryPublish"},"version":"1.0.0"},"outcome":{"kind":"published"}}]}'
prev=''
for a in "$@"; do
  [[ "$prev" == '--receipt' ]] && printf '%s' "$receipt" > "$a"
  prev="$a"
done
printf '%s\n' "$receipt"
"""
FAKE_GH = "#!/usr/bin/env bash\nprintf 'gh %s\\n' \"$*\" >> \"$CAPTURE\"\n[[ \"$1 $2\" == 'pr list' ]] && echo '[]'\n[[ \"$1 $2\" == 'api repos/orin-dx/callisto' ]] && echo main\nexit 0\n"
FAKE_GIT = "#!/usr/bin/env bash\n[[ \"$1\" == rev-parse ]] && echo 0123456789abcdef0123456789abcdef01234567\nexit 0\n"

failures = []


def case(label, inputs, expect_code, expect_calls, expect_outputs):
    with tempfile.TemporaryDirectory() as tmp:
        bin_dir, runner_temp, handoff = (os.path.join(tmp, d) for d in ("bin", "runner-temp", "handoff"))
        for d in (bin_dir, runner_temp, handoff):
            os.makedirs(d)
        open(os.path.join(handoff, "release-intent.json"), "w").close()
        for name, body in (("callisto", FAKE_CALLISTO), ("gh", FAKE_GH), ("git", FAKE_GIT)):
            path = os.path.join(bin_dir, name)
            with open(path, "w") as f:
                f.write(body)
            os.chmod(path, 0o755)
        capture = os.path.join(tmp, "capture")
        open(capture, "w").close()
        env = {
            "PATH": f"{bin_dir}:/usr/bin:/bin", "HOME": tmp, "TMPDIR": runner_temp, "RUNNER_TEMP": runner_temp,
            "CAPTURE": capture, "GITHUB_SHA": "abc123", "GITHUB_REPOSITORY": "orin-dx/callisto",
        }
        inputs = {k: v.replace("$HANDOFF", handoff) for k, v in inputs.items()}
        code, outputs = run_action(inputs, env)
        calls = open(capture).read().replace(handoff, "$HANDOFF")
    problems = []
    if (code == 0) != (expect_code == 0):
        problems.append(f"exit {code}")
    problems += [f"no call matching {c!r}" for c in expect_calls if not re.search(c, calls)]
    problems += [f"output {k}={outputs.get(k)!r}, want {v!r}" for k, v in expect_outputs.items() if outputs.get(k) != v]
    if expect_code and calls:
        problems.append("a rejected mode still ran commands")
    if problems:
        failures.append(label)
        print(f"FAIL: {label}: {'; '.join(problems)}\n---calls---\n{calls}")
    else:
        print(f"PASS: {label}")


case(
    "mode version-pr leaves naming the release branch to Callisto",
    {"setup_callisto": "false", "branch": "release/1.0"},
    0,
    [r"(?m)^--format json release-pr decide .*--base-branch release/1\.0 --default-branch main$"],
    {"hasChangesets": "false", "published": "false", "publishedPackages": "[]"},
)
case(
    "mode version-pr passes a configured release branch through",
    {"setup_callisto": "false", "release_branch": "my/release"},
    0,
    [r"(?m)^--format json release-pr decide .*--base-branch main --release-branch my/release$"],
    {"hasChangesets": "false", "published": "false", "publishedPackages": "[]"},
)
case(
    "mode release runs callisto release and fills the outputs from its receipt",
    {"setup_callisto": "false", "mode": "release"},
    0,
    [r"(?m)^--format json release --receipt \S+$"],
    {"published": "true", "publishedPackages": '["cargo/app"]'},
)
case(
    "mode execute runs release execute on the handoff and fills the outputs",
    {"setup_callisto": "false", "mode": "execute", "handoff": "$HANDOFF"},
    0,
    [r"(?m)^release execute --intent \$HANDOFF/release-intent\.json --receipt \S+ --orchestration-revision abc123$"],
    {"published": "true", "publishedPackages": '["cargo/app"]'},
)
case("an unsupported mode fails before any command runs", {"setup_callisto": "false", "mode": "publish"}, 1, [], {})
sys.exit(1 if failures else 0)
PY
