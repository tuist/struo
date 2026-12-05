from contextlib import redirect_stdout
import io
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET

from compare import summarize


RUN = Path(__file__).parent / "runs/2026-12-03-4d143382-600"


class SummaryTests(unittest.TestCase):
    def test_complete_run_reproduces_the_retained_report(self):
        with tempfile.TemporaryDirectory() as temporary, redirect_stdout(io.StringIO()):
            output = Path(temporary)
            for name in ("meta.json", "samples.jsonl", "validation.jsonl"):
                shutil.copyfile(RUN / name, output / name)
            summarize(output)
            self.assertEqual((output / "RESULTS.md").read_bytes(), (RUN / "RESULTS.md").read_bytes())

    def test_missing_untimed_build_cannot_publish_report(self):
        for phase in ("prime", "revert"):
            for tool in ("xcodebuild", "struo"):
                with self.subTest(phase=phase, tool=tool), tempfile.TemporaryDirectory() as temporary:
                    output = Path(temporary)
                    shutil.copyfile(RUN / "meta.json", output / "meta.json")
                    trial = f"{phase}--{tool}--0"
                    for name, key, dropped in (("samples.jsonl", "log", f"raw/{trial}"),
                                               ("validation.jsonl", "trial", trial)):
                        lines = (RUN / name).read_text().splitlines(keepends=True)
                        (output / name).write_text("".join(line for line in lines if json.loads(line)[key] != dropped))
                    with redirect_stdout(io.StringIO()), self.assertRaisesRegex(ValueError, f"Incomplete or failed benchmark: {phase}"):
                        summarize(output)
                    self.assertFalse((output / "RESULTS.md").exists())


class ShapeTests(unittest.TestCase):
    def cli(self, script, output, *options, env=None):
        return subprocess.run([sys.executable, "-B", str(RUN.parent.parent / script), str(output),
                               "--tier", "smoke", *options], capture_output=True, text=True, env=env)

    def test_invalid_shapes_are_rejected_before_creating_output(self):
        cases = [
            (("--prebuilt-frameworks", "0"), "count must be positive"),
            (("--external-prebuilts",), "--external-prebuilts requires --prebuilt-frameworks"),
            (("--projects", "11"), "--projects cannot exceed"),
            (("--objc-sources", "-1"), "count must be positive"),
        ]
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / "output"
            for script in ("generate.py", "compare.py"):
                for options, message in cases:
                    with self.subTest(script=script, options=options):
                        result = self.cli(script, output, *options)
                        self.assertEqual(result.returncode, 2, result.stderr)
                        self.assertIn(message, result.stderr)
                        self.assertFalse(output.exists())

    def test_failed_prebuilt_generation_only_removes_new_directories(self):
        for existing in (None, "workspace", "prebuilts"):
            with self.subTest(existing=existing), tempfile.TemporaryDirectory() as temporary:
                parent = Path(temporary) / "output"
                destinations = {"workspace": parent / "workspace", "prebuilts": parent / "workspace-prebuilts"}
                if existing:
                    destinations[existing].mkdir(parents=True)
                    (destinations[existing] / "keep").write_text("existing output")
                env = os.environ | {"DEVELOPER_DIR": str(Path(temporary) / "missing-xcode")}
                result = self.cli("generate.py", destinations["workspace"], "--prebuilt-frameworks", "1",
                                  "--external-prebuilts", env=env)
                self.assertNotEqual(result.returncode, 0)
                if not existing:
                    self.assertIn("xcrun", result.stderr)
                    self.assertFalse(parent.exists())
                for name, path in destinations.items():
                    if name == existing:
                        self.assertEqual((path / "keep").read_text(), "existing output")
                    else:
                        self.assertFalse(path.exists(), result.stderr)

    def test_shapes_reach_the_app_target_and_workspace(self):
        with tempfile.TemporaryDirectory() as temporary:
            root = Path(temporary) / "workspace"
            result = self.cli("generate.py", root, "--projects", "3", "--objc-sources", "2", "--attached-library")
            self.assertEqual(result.returncode, 0, result.stderr)
            workspace = ET.parse(root / "BenchmarkApp.xcworkspace/contents.xcworkspacedata")
            projects = [file.attrib["location"].removeprefix("group:") for file in workspace.findall("FileRef")]
            self.assertEqual(len(projects), 3)
            for project in projects:
                with (root / project / "project.pbxproj").open("rb") as file:
                    objects = plistlib.load(file)["objects"]
                targets = [target for target in objects.values() if target["isa"] == "PBXNativeTarget"]
                self.assertTrue(any(target["name"].startswith("Module") for target in targets))
                if project != "BenchmarkApp.xcodeproj":
                    continue
                app, = [target for target in targets if target["name"] == "BenchmarkApp"]
                phases = [objects[phase] for phase in app["buildPhases"]]
                sources, = [phase for phase in phases if phase["isa"] == "PBXSourcesBuildPhase"]
                paths = {objects[objects[build_file]["fileRef"]]["path"] for build_file in sources["files"]}
                self.assertEqual({path for path in paths if "BenchmarkTile" in path},
                                 {"BenchmarkApp/BenchmarkTile000.m", "BenchmarkApp/BenchmarkTile001.m"})
                configs = objects[app["buildConfigurationList"]]["buildConfigurations"]
                settings = objects[configs[0]]["buildSettings"]
                self.assertIn("-lcompression", settings["OTHER_LDFLAGS"])
