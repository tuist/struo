"""Runs the workflow's planning script against simulated GitHub events.

Set STRUO_BIN to the struo binary under test. GitHub itself is not involved:
the test feeds event payloads the way the runner does and then runs each
matched trigger the way the matrix job does.
"""

import json
import os
import pathlib
import re
import subprocess
import tempfile
import textwrap
import unittest

PACKAGE = pathlib.Path(__file__).resolve().parents[1]
WORKFLOW = (PACKAGE / "struo.yml").read_text()
GUIDE = PACKAGE.parents[1] / "web/priv/docs/guide/infrastructure/github-actions.md"
STRUO = os.environ.get("STRUO_BIN", "struo")

CHECK_KIND = """\
def _impl(ctx):
    out = declare_output(ctx["capability"] + ".txt")
    write_path(out, ctx["label"]["id"])
    return {"out": out}

check = target_kind(
    attrs = [],
    capabilities = [capability("build", ["default"]), capability("test", ["default"])],
    impl = _impl,
)
"""

ROOT = """\
load("modules/check.star", "check")

LINUX = {"os": "linux", "arch": "x86_64", "tokens": []}

trigger(
    id = "verify-changes",
    on = {"event": "vcs.change_proposed", "refs": ["refs/heads/main"]},
    invoke = [{"affected": True, "capability": "test", "configuration": LINUX}],
)

trigger(
    id = "release",
    on = {"event": "vcs.ref_changed", "refs": ["refs/heads/release/*"]},
    invoke = [{"target": "beta/beta_test", "capability": "test", "configuration": LINUX}],
)

trigger(
    id = "nightly",
    on = {"event": "schedule", "refs": ["refs/heads/main"]},
    invoke = [{"affected": True, "capability": "test", "configuration": {"os": "macos", "arch": "arm64", "tokens": []}}],
)
"""


def planning_script():
    match = re.search(r"python3 - <<'PY'\n(.*?)\n\s*PY\n", WORKFLOW, re.S)
    return textwrap.dedent(match.group(1))


class WorkflowTest(unittest.TestCase):
    def setUp(self):
        self.scratch = pathlib.Path(tempfile.mkdtemp())
        self.repo = self.scratch / "repo"
        bin_dir = self.scratch / "bin"
        bin_dir.mkdir()
        (bin_dir / "struo").symlink_to(pathlib.Path(STRUO).resolve() if os.sep in STRUO else STRUO)
        self.env = {**os.environ, "PATH": f"{bin_dir}:{os.environ['PATH']}", "RUNNER_TEMP": str(self.scratch)}
        self.env["XDG_STATE_HOME"] = str(self.scratch / "state")
        self.env.pop("STRUO_DEFINITION_REVISION", None)
        for package in ("alpha", "beta"):
            self.write(f"{package}/data.txt", "one\n")
            self.write(
                f"{package}/struo.star",
                f'load("modules/check.star", "check")\ncheck(name = "{package}_test", srcs = ["data.txt"])\n',
            )
        self.write(".gitignore", ".struo/\n")
        self.write("modules/check.star", CHECK_KIND)
        self.write("struo.star", ROOT)
        self.git("init", "-q", "-b", "main")
        self.base = self.commit("base")
        self.git("update-ref", "refs/remotes/origin/main", self.base)
        self.write("alpha/data.txt", "two\n")
        self.head = self.commit("change alpha")

    def write(self, path, content):
        file = self.repo / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_text(content)

    def git(self, *args):
        return subprocess.run(["git", "-C", str(self.repo), *args], check=True, capture_output=True, text=True).stdout.strip()

    def commit(self, message):
        self.git("add", ".")
        self.git("-c", "user.name=Test", "-c", "user.email=test@example.invalid", "-c", "commit.gpgsign=false",
                 "commit", "-qm", message)
        return self.git("rev-parse", "HEAD")

    def plan(self, name, payload, **env):
        event = self.scratch / "github-event.json"
        event.write_text(json.dumps({"repository": {"default_branch": "main"}, **payload}))
        output = self.scratch / "output"
        output.write_text("")
        environment = {
            **self.env,
            "GITHUB_EVENT_NAME": name,
            "GITHUB_EVENT_PATH": str(event),
            "GITHUB_OUTPUT": str(output),
            "GITHUB_STEP_SUMMARY": str(self.scratch / "summary"),
            "DEFAULT_BRANCH": "main",
            **env,
        }
        process = subprocess.run(["python3", "-I", "-c", planning_script()], cwd=self.repo, env=environment,
                                 capture_output=True, text=True, timeout=120)
        values = dict(line.split("=", 1) for line in output.read_text().splitlines())
        return process, {key: json.loads(value) if key != "definition" else value for key, value in values.items()}

    def run_trigger(self, definition, observation, trigger):
        subprocess.run(["struo", "edit", "activate-triggers", "--revision", definition], cwd=self.repo, env=self.env,
                       check=True, capture_output=True)
        event = self.scratch / "struo-event.json"
        event.write_text(json.dumps(observation))
        process = subprocess.run(["struo", "--format", "json", "run", "--trigger", trigger, "--event", str(event)],
                                 cwd=self.repo, env=self.env, capture_output=True, text=True, timeout=120)
        self.assertEqual(process.returncode, 0, process.stdout + process.stderr)
        return json.loads(process.stdout)

    def test_pull_request_runs_the_tests_its_change_affects(self):
        process, outputs = self.plan("pull_request", {"pull_request": {
            "base": {"ref": "main", "sha": self.base},
            "head": {"sha": self.head},
        }})
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(outputs["observation"], {
            "event": "vcs.change_proposed", "ref": "refs/heads/main", "revision": self.head, "base": self.base,
        })
        self.assertEqual(outputs["triggers"], [{"id": "verify-changes", "runner": "ubuntu-latest"}])
        record = self.run_trigger(outputs["definition"], outputs["observation"], "verify-changes")
        self.assertEqual([o["invocation"]["target"] for o in record["outcomes"]], ["alpha/alpha_test"])

    def test_push_matches_a_ref_pattern(self):
        process, outputs = self.plan("push", {"ref": "refs/heads/release/2.0", "before": self.base, "after": self.head})
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(outputs["observation"]["base"], self.base)
        self.assertEqual(outputs["triggers"], [{"id": "release", "runner": "ubuntu-latest"}])
        record = self.run_trigger(outputs["definition"], outputs["observation"], "release")
        self.assertEqual(record["status"], "passed")

    def test_new_branch_push_has_no_base(self):
        process, outputs = self.plan("push", {"ref": "refs/heads/release/2.0", "before": "0" * 40, "after": self.head})
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertNotIn("base", outputs["observation"])

    def test_unmatched_event_selects_nothing(self):
        process, outputs = self.plan("push", {"ref": "refs/heads/feature", "before": self.base, "after": self.head})
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(outputs["triggers"], [])

    def test_schedule_routes_to_the_matching_runner(self):
        process, outputs = self.plan("schedule", {}, GITHUB_REF="refs/heads/main", GITHUB_SHA=self.head)
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(outputs["triggers"], [{"id": "nightly", "runner": "macos-latest"}])

    def test_triggers_come_from_the_default_branch_not_the_candidate(self):
        self.write("struo.star", ROOT.replace('"refs/heads/main"]},\n    invoke = [{"affected"', '"refs/heads/other"]},\n    invoke = [{"affected"', 1))
        candidate = self.commit("narrow the trigger")
        process, outputs = self.plan("pull_request", {"pull_request": {
            "base": {"ref": "main", "sha": self.base},
            "head": {"sha": candidate},
        }})
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(outputs["definition"], self.base)
        self.assertEqual([t["id"] for t in outputs["triggers"]], ["verify-changes"])

    def test_unsupported_platform_fails_the_plan(self):
        self.write("struo.star", ROOT.replace('"os": "macos", "arch": "arm64"', '"os": "windows", "arch": "x86_64"'))
        definition = self.commit("windows nightly")
        process, _ = self.plan("schedule", {}, GITHUB_REF="refs/heads/main", GITHUB_SHA=definition,
                               STRUO_DEFINITION_REVISION=definition)
        self.assertNotEqual(process.returncode, 0)
        self.assertIn("Trigger nightly needs one of", process.stderr)

    def test_guide_shows_this_workflow(self):
        self.assertIn(WORKFLOW, GUIDE.read_text())


if __name__ == "__main__":
    unittest.main()
