from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


class ShellSpecCoverageTests(unittest.TestCase):
    def test_matrix_requires_positive_coverage_and_preserves_failures(self):
        scenarios = [
            (
                "platform coverage",
                '<testcase classname="a" name="apple"/><testcase classname="a" name="linux"><skipped/></testcase>',
                '<testcase classname="a" name="apple"><skipped/></testcase><testcase classname="a" name="linux"/>',
                0,
                "2 examples, 0 failed, 0 without passing coverage",
            ),
            (
                "all skipped",
                '<testcase classname="a" name="missing"><skipped/></testcase>',
                '<testcase classname="a" name="missing"><skipped/></testcase>',
                1,
                "never passed on any runner",
            ),
            (
                "ShellSpec skip format",
                '<testcase classname="a" name="missing"><skip message="requires the Apple toolchain"/></testcase>',
                '<testcase classname="a" name="missing"><skip message="requires the Apple toolchain"/></testcase>',
                1,
                "never passed on any runner",
            ),
            (
                "failure cannot be masked",
                '<testcase classname="a" name="broken"><failure/></testcase>',
                '<testcase classname="a" name="broken"/>',
                1,
                "failed on a runner",
            ),
            (
                "error cannot be masked",
                '<testcase classname="a" name="broken"><error/></testcase>',
                '<testcase classname="a" name="broken"/>',
                1,
                "failed on a runner",
            ),
            (
                "empty evidence",
                "",
                '<testcase classname="a" name="one"/>',
                1,
                "No examples reported",
            ),
            (
                "duplicate identity",
                '<testcase classname="a" name="one"/><testcase classname="a" name="one"/>',
                '<testcase classname="a" name="one"/>',
                1,
                "duplicate example identity",
            ),
            (
                "missing identity",
                '<testcase name="one"/>',
                '<testcase classname="a" name="one"/>',
                1,
                "Missing example identity",
            ),
        ]
        script = Path(__file__).with_name("check_shellspec_coverage.py")
        for name, first, second, expected, message in scenarios:
            with self.subTest(name=name), tempfile.TemporaryDirectory() as directory:
                paths = [Path(directory) / "macos.xml", Path(directory) / "linux.xml"]
                for path, body in zip(paths, [first, second]):
                    path.write_text(
                        f"<testsuites><testsuite>{body}</testsuite></testsuites>"
                    )
                inventory = Path(directory) / "inventory.xml"
                inventory.write_text(
                    f"<testsuites><testsuite>{second}</testsuite></testsuites>"
                )
                result = subprocess.run(
                    [
                        sys.executable,
                        str(script),
                        "--inventory",
                        str(inventory),
                        *map(str, paths),
                    ],
                    capture_output=True,
                    text=True,
                )
                self.assertEqual(
                    result.returncode, expected, result.stdout + result.stderr
                )
                self.assertIn(message, result.stdout + result.stderr)

    def test_missing_report_is_not_passing_evidence(self):
        script = Path(__file__).with_name("check_shellspec_coverage.py")
        with tempfile.TemporaryDirectory() as directory:
            inventory = Path(directory) / "inventory.xml"
            inventory.write_text(
                '<testsuites><testcase classname="a" name="one"/></testsuites>'
            )
            result = subprocess.run(
                [
                    sys.executable,
                    str(script),
                    "--inventory",
                    str(inventory),
                    str(Path(directory) / "absent.xml"),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 1)
            self.assertIn("Invalid ShellSpec coverage evidence", result.stderr)

    def test_aggregate_errors_cannot_be_masked_by_passing_cases(self):
        script = Path(__file__).with_name("check_shellspec_coverage.py")
        with tempfile.TemporaryDirectory() as directory:
            inventory = Path(directory) / "inventory.xml"
            case = '<testcase classname="a" name="one"/>'
            inventory.write_text(f"<testsuites>{case}</testsuites>")
            report = Path(directory) / "report.xml"
            for tag in ["testsuite", "testsuites"]:
                for attribute in ["errors", "failures"]:
                    with self.subTest(tag=tag, attribute=attribute):
                        report.write_text(f'<{tag} {attribute}="1">{case}</{tag}>')
                        result = subprocess.run(
                            [
                                sys.executable,
                                str(script),
                                "--inventory",
                                str(inventory),
                                str(report),
                            ],
                            capture_output=True,
                            text=True,
                        )
                        self.assertEqual(result.returncode, 1)
                        self.assertIn(
                            "Report declares failures or errors", result.stderr
                        )

    def test_reports_cannot_omit_inventory_examples(self):
        script = Path(__file__).with_name("check_shellspec_coverage.py")
        with tempfile.TemporaryDirectory() as directory:
            inventory = Path(directory) / "inventory.xml"
            inventory.write_text(
                '<testsuites><testcase classname="a" name="one"/><testcase classname="a" name="omitted"/></testsuites>'
            )
            report = Path(directory) / "report.xml"
            report.write_text(
                '<testsuites><testcase classname="a" name="one"/></testsuites>'
            )
            result = subprocess.run(
                [
                    sys.executable,
                    str(script),
                    "--inventory",
                    str(inventory),
                    str(report),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 1)
            self.assertIn("omitted: never passed on any runner", result.stdout)

    def test_repeated_names_require_all_instances_to_pass_on_one_runner(self):
        script = Path(__file__).with_name("check_shellspec_coverage.py")
        with tempfile.TemporaryDirectory() as directory:
            case = '<testcase classname="a" name="parameterized"/>'
            inventory = Path(directory) / "inventory.xml"
            inventory.write_text(f"<testsuites>{case}{case}</testsuites>")
            report = Path(directory) / "report.xml"
            report.write_text(f"<testsuites>{case}</testsuites>")
            result = subprocess.run(
                [
                    sys.executable,
                    str(script),
                    "--inventory",
                    str(inventory),
                    str(report),
                    str(report),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 1)
            self.assertIn(
                "2 examples, 0 failed, 1 without passing coverage", result.stdout
            )
            report.write_text(f"<testsuites>{case}{case}</testsuites>")
            result = subprocess.run(
                [
                    sys.executable,
                    str(script),
                    "--inventory",
                    str(inventory),
                    str(report),
                ],
                capture_output=True,
                text=True,
            )
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
