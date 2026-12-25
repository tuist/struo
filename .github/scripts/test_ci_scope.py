from pathlib import Path
import re
import subprocess
import tempfile
import unittest

import ci_scope

ROOT = Path(__file__).resolve().parents[2]


class ScopeTests(unittest.TestCase):
    def test_files_reach_the_jobs_that_can_read_them(self):
        scenarios = [
            ("crates/struo-cas/src/gc.rs", True, True),
            ("fixtures/gradle_locked/gradle.lockfile", True, True),
            ("Cargo.lock", True, True),
            (".github/actions/java/action.yml", True, True),
            ("a-directory-nobody-classified/file", True, True),
            ("spec/exec_spec.sh", True, False),
            ("web/lib/struo_site/changelog.ex", False, False),
            ("rfcs/0003-test-selection-and-scheduling.md", False, False),
            ("README.md", False, False),
            # A struo-cli unit test includes this page.
            ("web/priv/docs/reference/mcp/tools.md", True, True),
            # Only a spec follows this page.
            ("web/priv/docs/guide/getting-started.md", True, False),
        ]
        for path, rust_jobs, graph_tests in scenarios:
            with self.subTest(path):
                self.assertEqual(ci_scope.needs_rust_jobs(path), rust_jobs)
                self.assertEqual(ci_scope.needs_graph_tests(path), graph_tests)

    def test_base_is_the_newest_checked_commit_the_head_contains(self):
        with tempfile.TemporaryDirectory() as directory:

            def git(*args):
                command = ["git", "-c", "user.name=t", "-c", "user.email=t@example.com", *args]
                return subprocess.run(
                    command, cwd=directory, check=True, capture_output=True, text=True
                ).stdout.strip()

            def commit(name):
                git("commit", "--quiet", "--allow-empty", "-m", name)
                return git("rev-parse", "HEAD")

            git("init", "--quiet", "--initial-branch=main")
            first, second = commit("first"), commit("second")
            git("checkout", "--quiet", "-b", "side", first)
            side = commit("side")
            original = ci_scope.subprocess.run
            ci_scope.subprocess.run = lambda command, **options: original(
                command, cwd=directory, **options
            )
            try:
                self.assertEqual(ci_scope.last_checked([side, second, first], second), second)
                self.assertEqual(ci_scope.last_checked([side, first], second), first)
                self.assertIsNone(ci_scope.last_checked([side], second))
            finally:
                ci_scope.subprocess.run = original


class DeclaredInputTests(unittest.TestCase):
    def test_test_targets_declare_the_files_they_include_from_other_directories(self):
        """Selection and the cache only see files that struo.star names."""
        manifest = (ROOT / "struo.star").read_text()
        tests = set(re.findall(r'crate_root = "(tests/[^"]+)\.rs"', manifest))
        for source in sorted((ROOT / "crates").glob("*/**/*.rs")):
            crate = ROOT / "crates" / source.relative_to(ROOT / "crates").parts[0]
            inside = source.relative_to(crate)
            if inside.parts[0] == "tests" and str(Path(*inside.parts[:2]).with_suffix("")) not in tests:
                continue
            for name in re.findall(r'include(?:_str|_bytes)?!\(\s*"([^"]+)"', source.read_text()):
                included = (source.parent / name).resolve()
                if included.is_relative_to(crate):
                    continue
                path = included.relative_to(ROOT)
                declared = [f"../../{path}"] + [f"../../{parent}/**" for parent in path.parents]
                with self.subTest(source=str(source.relative_to(ROOT)), included=str(path)):
                    self.assertTrue(any(f'"{pattern}"' in manifest for pattern in declared))


if __name__ == "__main__":
    unittest.main()
