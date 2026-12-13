import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
import zipfile


class SelectedGraphTest(unittest.TestCase):
    def setUp(self):
        self.install = Path(os.environ["STRUO_BAZEL_INSTALL_BASE"])
        self.classes = os.environ["STRUO_BAZEL_BRIDGE_CLASSPATH"]
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        (self.root / "MODULE.bazel").write_text(
            'fail("NATIVE_MODULE_EVALUATION_MUST_NOT_RUN")\n'
        )
        (self.root / "MODULE.bazel.lock").write_text(
            '{"lockFileVersion":28,"future":{"sentinel":1}}\n'
        )
        (self.root / "BUILD.bazel").write_text(
            'filegroup(name="fast", srcs=["@renamed//:data"])\n'
            'filegroup(name="slow", srcs=["@slow//:data"])\n'
            'filegroup(name="forbidden", srcs=["@hidden//:data"])\n'
        )
        (self.root / "repos/lib").mkdir(parents=True)
        (self.root / "repos/lib/BUILD.bazel").write_text(
            'filegroup(name="data", srcs=["data.txt"], visibility=["//visibility:public"])\n'
        )
        (self.root / "repos/lib/data.txt").write_text("selected version two\n")
        self.graph = {
            "format": 1,
            "modules": [
                {"key": "<root>", "name": "app", "version": "", "repo_name": "app",
                 "canonical_name": "", "deps": {"renamed": "lib@2", "slow": "slow@1"}},
                {"key": "lib@2", "name": "lib", "version": "2", "repo_name": "lib",
                 "canonical_name": "lib+", "deps": {}},
                {"key": "slow@1", "name": "slow", "version": "1", "repo_name": "slow",
                 "canonical_name": "slow+", "deps": {}},
            ],
            "extensions": [],
            "repositories": {
                "lib+": {"state": "ready", "root": "repos/lib", "producer": "fetch_lib"},
                "slow+": {"state": "pending", "producer": "fetch_slow"},
            },
        }

    def tearDown(self):
        self.temporary.cleanup()

    def invoke(self, expression, main="dev.struo.bazel.SelectedMain", extra=(), verb="query"):
        selected = self.root / "selected.json"
        selected.write_text(json.dumps(self.graph))
        install_key = (self.install / "install_base_key").read_text().strip()
        command = [str(self.install / "embedded_tools/jdk/bin/java"), "-Xmx384m"]
        command += [f"--add-opens=java.base/{name}=ALL-UNNAMED"
                    for name in ("java.lang", "java.lang.invoke")]
        command += [f"--add-exports=java.base/{name}=ALL-UNNAMED"
                    for name in ("jdk.internal.misc", "jdk.internal.vm", "sun.nio.ch")]
        command += ["-cp", self.classes + os.pathsep + str(self.install / "A-server.jar"), main,
                    "--batch", f"--install_base={self.install}", f"--install_md5={install_key}",
                    f"--output_base={self.root / 'output'}", f"--output_user_root={self.root / 'user'}",
                    f"--failure_detail_out={self.root / 'failure.rawproto'}",
                    f"--workspace_directory={self.root}"]
        if main == "dev.struo.bazel.SelectedMain":
            command += [f"--struo_selected_graph={selected}"]
        command += [verb, expression, "--repo_contents_cache=",
                    "--incompatible_autoload_externally=",
                    "--loading_phase_threads=2", "--noshow_progress", *extra]
        return subprocess.run(command, cwd=self.root, capture_output=True, text=True, timeout=30)

    def prepare_selected_extension(self):
        (self.root / "extension.bzl").write_text(
            "def _repo(ctx):\n"
            "    fail('REPOSITORY_IMPLEMENTATION_MUST_NOT_RUN')\n"
            "write = repository_rule(implementation=_repo, attrs={'text': attr.string()})\n"
            "def _impl(ctx):\n"
            "    texts = []\n"
            "    for mod in ctx.modules:\n"
            "        for tag in mod.tags.item:\n"
            "            texts.append(mod.name + ':' + str(tag.source) + ':' + str(ctx.is_dev_dependency(tag)))\n"
            "    write(name='data', text='|'.join(texts))\n"
            "    write(name='unimported', text='also generated')\n"
            "files = module_extension(implementation=_impl, tag_classes={'item': tag_class(attrs={'source': attr.label()})})\n"
        )
        self.graph["extensions"] = [{
            "label": "@@//:extension.bzl", "name": "files", "unique_name": "+files",
            "repositories": ["data"], "overrides": {},
            "usages": [
                {"module_key": "<root>", "imports": {"renamed_data": "data"}, "dev_dependency": True},
                {"module_key": "lib@2", "imports": {}},
            ],
            "tags": [
                {"module_key": "<root>", "tag": "item", "values": {"source": ":root.txt"}, "dev_dependency": True},
                {"module_key": "lib@2", "tag": "item", "values": {"source": ":dep.txt"}, "dev_dependency": False},
            ],
        }]
        self.graph["repositories"]["+files+data"] = {"state": "pending", "producer": "generate_data"}

    def test_selected_extension_evaluates_native_tags_without_resolving_or_fetching(self):
        import io
        self.prepare_selected_extension()
        lock = (self.root / "MODULE.bazel.lock").read_bytes()
        result = self.invoke_driver("extension", "+files")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            outcome = json.loads(archive.read("outcome.json"))
            self.assertEqual(outcome["status"], "complete", archive.read("stderr.txt").decode())
            extension = json.loads(archive.read("stdout.txt"))
            self.assertEqual(extension["generatedRepoSpecs"]["data"]["attributes"]["text"],
                             "app:@@//:root.txt:True|lib:@@lib+//:dep.txt:False")
            self.assertEqual(set(extension["generatedRepoSpecs"]), {"data", "unimported"})
            self.assertEqual(extension["canonicalRepositories"], {"+files+data": "data", "+files+unimported": "unimported"})
            self.assertEqual(extension["lockFileInfo"]["factor"], "general")
            self.assertEqual(extension["lockFileInfo"]["entry"]["generatedRepoSpecs"], extension["generatedRepoSpecs"])
            self.assertNotIn(b"MUST_NOT_RUN", archive.read("stderr.txt"))
            self.assertEqual(outcome["repositories"], [])
        self.assertEqual((self.root / "MODULE.bazel.lock").read_bytes(), lock)
        self.assertFalse((self.root / "output").exists())

    def test_selected_extension_uses_only_explicit_native_lock_authority(self):
        import io
        self.prepare_selected_extension()

        def evaluate():
            result = self.invoke_driver("extension", "+files")
            self.assertEqual(result.returncode, 0, result.stderr.decode())
            with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
                self.assertEqual(json.loads(archive.read("outcome.json"))["status"], "complete", archive.read("stderr.txt").decode())
                return json.loads(archive.read("stdout.txt"))

        original = evaluate()
        entry = original["lockFileInfo"]["entry"]
        entry["generatedRepoSpecs"]["data"]["attributes"]["text"] = "explicit native locked spec"
        lock = {"lockFileVersion": 28, "registryFileHashes": {}, "selectedYankedVersions": {},
                "moduleExtensions": {"//:extension.bzl%files": {"general": entry}}}
        path = self.root / "MODULE.bazel.lock"
        path.write_text(json.dumps(lock))
        before = path.read_bytes()
        self.assertEqual(evaluate()["generatedRepoSpecs"]["data"]["attributes"]["text"],
                         "app:@@//:root.txt:True|lib:@@lib+//:dep.txt:False")
        self.graph["extension_lockfile"] = lock
        self.assertEqual(evaluate()["generatedRepoSpecs"]["data"]["attributes"]["text"],
                         "explicit native locked spec")
        self.assertEqual(path.read_bytes(), before)

    def test_raw_lock_context_retains_native_recorded_absence(self):
        lock = {"lockFileVersion": 28, "registryFileHashes": {
            "https://registry.example/modules/absent/1/MODULE.bazel": "not found"
        }}
        self.graph["extension_lockfile_json"] = json.dumps(lock)
        before = (self.root / "MODULE.bazel.lock").read_bytes()
        result = self.invoke("//:fast")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.root / "MODULE.bazel.lock").read_bytes(), before)
        self.graph["extension_lockfile"] = lock
        result = self.invoke("//:fast")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("exactly one encoding", result.stderr)

    def test_selected_extension_rejects_tags_without_matching_native_usage_flags(self):
        for mutation in ("tag", "transitive"):
            with self.subTest(mutation=mutation):
                self.prepare_selected_extension()
                extension = self.graph["extensions"][0]
                if mutation == "tag":
                    extension["tags"][0]["dev_dependency"] = False
                else:
                    extension["usages"][1]["dev_dependency"] = True
                    extension["tags"][1]["dev_dependency"] = True
                result = self.invoke_driver("extension", "+files")
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(b"extension", result.stderr)

    def test_selected_extension_reuses_a_genuine_native_lock_with_dependency_owned_aliases(self):
        import io
        self.prepare_selected_extension()
        self.graph["modules"] = self.graph["modules"][:2]
        self.graph["modules"][0]["deps"] = {"lib": "lib@", "bazel_tools": "bazel_tools@"}
        self.graph["modules"][0]["dependency_order"] = ["lib", "bazel_tools"]
        self.graph["modules"][1].update(key="lib@", deps={"workspace": "<root>", "bazel_tools": "bazel_tools@"})
        self.graph["modules"].append({"key": "bazel_tools@", "name": "bazel_tools", "version": "", "repo_name": "bazel_tools", "canonical_name": "bazel_tools", "deps": {}})
        self.graph["repositories"].pop("slow+")
        self.graph["repositories"]["bazel_tools"] = {"state": "ready", "root": "tools", "producer": "tools"}
        (self.root / "tools").mkdir()
        (self.root / "tools/MODULE.bazel").write_text("module(name='bazel_tools')\n")
        (self.root / "repos/lib/MODULE.bazel").write_text("module(name='lib', version='2')\nbazel_dep(name='app', repo_name='workspace')\ne=use_extension('@workspace//:extension.bzl', 'files')\n")
        (self.root / "MODULE.bazel").write_text("module(name='app')\nbazel_dep(name='lib')\nlocal_path_override(module_name='lib', path='repos/lib')\nlocal_path_override(module_name='bazel_tools', path='tools')\ne=use_extension('//:extension.bzl', 'files')\nuse_repo(e, renamed_data='data')\n")
        (self.root / "MODULE.bazel.lock").unlink()
        # `bazel mod` fetches every builtin module's sources; a query evaluates only this
        # extension, records it in the lockfile, and then stops at the refusing repository rule.
        native = self.invoke("@renamed_data//:all", main="com.google.devtools.build.lib.bazel.Bazel")
        self.assertNotEqual(native.returncode, 0)
        self.assertIn("REPOSITORY_IMPLEMENTATION_MUST_NOT_RUN", native.stderr)
        lock = json.loads((self.root / "MODULE.bazel.lock").read_text())
        lock["moduleExtensions"]["//:extension.bzl%files"]["general"]["generatedRepoSpecs"]["data"]["attributes"]["text"] = "GENUINE_NATIVE_LOCK_SENTINEL"
        self.graph["extension_lockfile"] = lock
        self.graph["extensions"][0]["usages"] = [
            {"module_key": "<root>", "imports": {"renamed_data": "data"}, "declaration_label": "@app//:extension.bzl"},
            {"module_key": "lib@", "imports": {}, "declaration_label": "@workspace//:extension.bzl"},
        ]
        self.graph["extensions"][0]["tags"] = []
        (self.root / "MODULE.bazel").write_text("fail('NATIVE_SELECTION_MUST_NOT_RUN')\n")
        result = self.invoke_driver("extension", "+files")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            self.assertEqual(json.loads(archive.read("outcome.json"))["status"], "complete", archive.read("stderr.txt").decode())
            evaluated = json.loads(archive.read("stdout.txt"))
            self.assertEqual(evaluated["generatedRepoSpecs"]["data"]["attributes"]["text"], "GENUINE_NATIVE_LOCK_SENTINEL")

    def test_selected_extension_preserves_ordered_native_string_dictionary_tags(self):
        import io
        self.prepare_selected_extension()
        (self.root / "extension.bzl").write_text(
            "def _repo(ctx):\n    fail('REPOSITORY_IMPLEMENTATION_MUST_NOT_RUN')\n"
            "write = repository_rule(implementation=_repo, attrs={'text': attr.string()})\n"
            "def _impl(ctx):\n"
            "    tag = ctx.modules[0].tags.item[0]\n"
            "    write(name='data', text=','.join(tag.settings.keys()) + '|' + '|'.join(tag.settings.values()))\n"
            "files = module_extension(implementation=_impl, tag_classes={'item': tag_class(attrs={'settings': attr.string_dict()})})\n"
        )
        self.graph["extensions"][0]["tags"] = [{
            "module_key": "<root>", "tag": "item", "dev_dependency": True,
            "values_json": '{"settings":{"z":"\'@@literal\'","a":"\'\'quoted\'\'"}}',
        }]
        result = self.invoke_driver("extension", "+files")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            self.assertEqual(json.loads(archive.read("outcome.json"))["status"], "complete", archive.read("stderr.txt").decode())
            value = json.loads(archive.read("stdout.txt"))
            self.assertEqual(value["generatedRepoSpecs"]["data"]["attributes"]["text"], "z,a|@@literal|'quoted'")

    def test_selected_extension_transitive_load_demands_a_producer_without_other_evaluation(self):
        import io
        self.prepare_selected_extension()
        extension = self.root / "extension.bzl"
        extension.write_text('load("@slow//:helper.bzl", "value")\n' + extension.read_text())
        result = self.invoke_driver("extension", "+files")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            outcome = json.loads(archive.read("outcome.json"))
            self.assertEqual(outcome["status"], "error")
            self.assertEqual(outcome["repositories"], [{"canonical_name": "slow+", "producer": "fetch_slow"}])
            self.assertEqual(archive.read("stdout.txt"), b"")
            self.assertNotIn(b"NATIVE_MODULE_EVALUATION_MUST_NOT_RUN", archive.read("stderr.txt"))

    def test_selected_extension_reports_native_load_cycles(self):
        self.prepare_selected_extension()
        extension = self.root / "extension.bzl"
        extension.write_text('load(":helper.bzl", "value")\n' + extension.read_text())
        (self.root / "helper.bzl").write_text('load(":extension.bzl", "files")\nvalue = 1\n')
        result = self.invoke("+files", verb="selected-extension")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("cycle", result.stderr.lower())
        self.assertIn("helper.bzl", result.stderr)

    def test_generated_repository_spec_survives_sorted_graph_transport_without_changing_order(self):
        import io
        self.prepare_selected_extension()
        (self.root / "extension.bzl").write_text(
            "def _repo(ctx):\n"
            "    ctx.file('data.txt', '|'.join(ctx.attr.settings) + ':' + ctx.attr.settings['z'])\n"
            "write = repository_rule(implementation=_repo, attrs={'settings': attr.string_dict()})\n"
            "def _impl(ctx):\n"
            "    write(name='data', settings={'z': '@@literal', 'a': 'second'})\n"
            "    write(name='unimported', settings={'z': 'unused'})\n"
            "files = module_extension(implementation=_impl)\n"
        )
        self.graph["extensions"][0]["tags"] = []
        result = self.invoke_driver("extension", "+files")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            self.assertEqual(json.loads(archive.read("outcome.json"))["status"], "complete", archive.read("stderr.txt").decode())
            evaluated = json.loads(archive.read("stdout.txt"))
        self.graph["extensions"][0]["repositories"] = ["data", "unimported"]
        self.graph["repositories"]["+files+unimported"] = {"state": "pending", "producer": "generate_unused"}
        self.graph["repository_evaluation"] = {
            "canonical_name": "+files+data",
            "spec_json": evaluated["repositorySpecsJson"]["data"],
        }
        self.graph = json.loads(json.dumps(self.graph, sort_keys=True))
        result = self.invoke_driver("repository")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            self.assertEqual(json.loads(archive.read("outcome.json"))["status"], "complete", archive.read("stderr.txt").decode())
            self.assertEqual(archive.read("repository/data.txt"), b"z|a:@@literal")
        self.assertFalse((self.root / "output").exists())
        self.assertEqual((self.root / "MODULE.bazel.lock").read_text(), '{"lockFileVersion":28,"future":{"sentinel":1}}\n')

    def test_sorted_graph_transport_preserves_native_dependency_breadth_first_order(self):
        import io
        self.graph["modules"][0]["deps"] = {"z": "lib@2", "a": "slow@1"}
        self.graph["modules"][0]["dependency_order"] = ["z", "a"]
        (self.root / "BUILD.bazel").write_text('filegroup(name="fast", srcs=["@z//:data"])\n')
        result = self.invoke_driver("query")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            self.assertEqual(json.loads(archive.read("outcome.json"))["status"], "complete", archive.read("stderr.txt").decode())
            self.assertIn(b"@z//:data", archive.read("stdout.txt"))

    def test_selected_dependency_is_usable_without_native_solving_or_unrelated_fetch(self):
        lock = hashlib.sha256((self.root / "MODULE.bazel.lock").read_bytes()).digest()
        result = self.invoke("deps(//:fast)")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("@renamed//:data.txt", result.stdout)
        self.assertIn("//:fast", result.stdout)
        self.assertFalse((self.root / "repos/slow").exists())
        self.assertEqual(hashlib.sha256((self.root / "MODULE.bazel.lock").read_bytes()).digest(), lock)
        outcome = json.loads((self.root / "output/struo-outcome.json").read_text())
        self.assertEqual(outcome, {"format": 1, "status": "complete", "exit_code": 0, "repositories": [],
                                   "configured_outputs_version": 1})

    def test_native_oracle_reaches_the_forbidden_module_evaluation(self):
        result = self.invoke("deps(//:fast)", main="com.google.devtools.build.lib.bazel.Bazel")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("NATIVE_MODULE_EVALUATION_MUST_NOT_RUN", result.stderr)

    def test_pending_dependency_names_its_producer_without_native_fallback(self):
        result = self.invoke("deps(//:slow)")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("STRUO_REPOSITORY_PENDING", result.stderr)
        self.assertIn("fetch_slow", result.stderr)
        self.assertNotIn("NATIVE_MODULE_EVALUATION_MUST_NOT_RUN", result.stderr)
        outcome = json.loads((self.root / "output/struo-outcome.json").read_text())
        self.assertEqual(outcome["status"], "error")
        self.assertEqual(outcome["exit_code"], result.returncode)
        self.assertEqual(outcome["repositories"], [{"canonical_name": "slow+", "producer": "fetch_slow"}])

    def test_canonical_first_reference_demands_only_its_declared_extension(self):
        self.prepare_selected_extension()
        self.graph["extension_producers"] = {"+files": "evaluate_files"}
        (self.root / "BUILD.bazel").write_text(
            "filegroup(name='canonical', srcs=['@@+files+unimported//:data'])\n"
        )
        result = self.invoke("deps(//:canonical)")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("STRUO_EXTENSION_PENDING", result.stderr)
        outcome = json.loads((self.root / "output/struo-outcome.json").read_text())
        self.assertEqual(outcome["repositories"], [
            {"canonical_name": "+files+unimported", "producer": "evaluate_files"}
        ])
        (self.root / "BUILD.bazel").write_text(
            "filegroup(name='canonical', srcs=['@@+files_other+unimported//:data'])\n"
        )
        result = self.invoke("deps(//:canonical)")
        self.assertNotEqual(result.returncode, 0)
        outcome = json.loads((self.root / "output/struo-outcome.json").read_text())
        self.assertEqual(outcome["repositories"], [])

    def test_partial_query_failure_is_not_a_retry_receipt(self):
        result = self.invoke("deps(//:slow)", extra=("--keep_going",))
        self.assertEqual(result.returncode, 3, result.stderr)
        self.assertIn("STRUO_REPOSITORY_PENDING", result.stderr)
        self.assert_error_outcome(result)

    def test_explicit_repository_evaluation_materializes_only_the_selected_spec(self):
        (self.root / "repo.bzl").write_text(
            "def _impl(ctx):\n"
            "    ctx.file('data.txt', ctx.attr.text)\n"
            "write_repository = repository_rule(implementation=_impl, attrs={'text': attr.string()})\n"
        )
        self.graph["repositories"]["lib+"] = {"state": "pending", "producer": "fetch_lib"}
        self.graph["repository_evaluation"] = {
            "canonical_name": "lib+",
            "spec": {"repoRuleId": "@@//:repo.bzl%write_repository", "attributes": {"text": "graph-owned source"}},
        }
        lock = (self.root / "MODULE.bazel.lock").read_bytes()
        result = self.invoke("--repo=@@lib+", verb="fetch")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.root / "output/external/lib+/data.txt").read_text(), "graph-owned source")
        self.assertFalse((self.root / "output/external/slow+").exists())
        self.assertNotIn("NATIVE_MODULE_EVALUATION_MUST_NOT_RUN", result.stderr)
        self.assertEqual((self.root / "MODULE.bazel.lock").read_bytes(), lock)

    def test_changed_root_patch_cannot_materialize_a_stale_selected_repository(self):
        patch = self.root / "fix.patch"
        patch.write_text("selection patch bytes\n")
        (self.root / "repo.bzl").write_text(
            "def _impl(ctx):\n"
            "    ctx.file('data.txt', ctx.read(ctx.attr.patches[0]))\n"
            "read_repository = repository_rule(implementation=_impl, attrs={'patches': attr.label_list()})\n"
        )
        self.graph["repositories"]["lib+"] = {"state": "pending", "producer": "fetch_lib"}
        self.graph["repository_evaluation"] = {
            "canonical_name": "lib+",
            "spec": {"repoRuleId": "@@//:repo.bzl%read_repository", "attributes": {"patches": ["@@//:fix.patch"]}},
            "patch_digests": {"fix.patch": hashlib.sha256(patch.read_bytes()).hexdigest()},
        }
        patch.write_text("different repository patch bytes\n")
        result = self.invoke("--repo=@@lib+", verb="fetch")
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("Bazel module patch changed after selection:", result.stderr)
        self.assertFalse((self.root / "output/external/lib+/data.txt").exists())

    def invoke_driver(self, operation, expression="deps(//:fast)", destination="-", flags=(), bootstrap=""):
        selected = self.root / "selected.json"
        selected.write_text(json.dumps(self.graph))
        request = self.root / "request.json"
        request.write_text(json.dumps({
            "install_base": str(self.install), "bridge": self.classes,
            "workspace": str(self.root), "selected_graph": str(selected),
            "operation": operation, "expression": expression,
            "flags": ["--incompatible_autoload_externally=", *flags],
        }))
        driver = Path(__file__).resolve().parents[1]
        command = [sys.executable, str(driver / "driver.py"), str(request), destination]
        if bootstrap:
            command = [sys.executable, "-c", "import sys; sys.path.insert(0, " + repr(str(driver))
                       + "); import driver; " + bootstrap + "; driver.main()", str(request), destination]
        return subprocess.run(command, capture_output=True, timeout=30)

    def test_driver_does_not_pass_launcher_environment_to_java(self):
        import io

        result = self.invoke_driver("query", bootstrap=(
            "import os; os.environ['JDK_JAVA_OPTIONS'] = '--invalid-launcher-only-option'; "
            "run = driver.run; driver.run = lambda r,d: run(dict(r, client_env={"
            "'JDK_JAVA_OPTIONS': '-Dstruo.declared=true'}),d)"))
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        self.assertEqual(json.loads(result.stderr)["status"], "complete")
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            self.assertIn(b"Picked up JDK_JAVA_OPTIONS: -Dstruo.declared=true", archive.read("stderr.txt"))

    @unittest.skipUnless(sys.platform == "darwin", "macOS JVM home lookup")
    def test_driver_gives_java_a_private_home_without_a_declared_home(self):
        import io

        result = self.invoke_driver("query", bootstrap=(
            "import os; os.environ['HOME'] = '/launcher-only-home'; "
            "run = driver.run; driver.run = lambda r,d: run(dict(r, client_env={"
            "'JDK_JAVA_OPTIONS': '-XshowSettings:properties'}),d)"))
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            self.assertRegex(archive.read("stderr.txt"),
                             rb"(?m)^    java\.library\.path = /[^\n]*/struo-bazel-[^/\n]+/Library/Java/Extensions$")

    def test_aquery_reports_configured_outputs_for_the_requested_alias(self):
        import io

        (self.root / "tools").mkdir()
        self.graph["modules"] = [dict(self.graph["modules"][0], deps={"bazel_tools": "bazel_tools@"})]
        self.graph["repositories"] = {}
        self.graph["modules"].append({
            "key": "bazel_tools@", "name": "bazel_tools", "version": "", "repo_name": "bazel_tools",
            "canonical_name": "bazel_tools", "deps": {},
        })
        self.graph["repositories"]["bazel_tools"] = {
            "state": "ready", "root": "tools", "producer": "tools",
        }
        (self.root / "BUILD.bazel").write_text(
            "load(':rules.bzl', 'sample')\n"
            "platform(name='host')\n"
            "alias(name='chosen-café', actual=':sample', tags=['manual'])\n"
            "sample(name='sample')\n"
        )
        (self.root / "rules.bzl").write_text(
            "def _impl(ctx):\n"
            "    files = [ctx.actions.declare_file(name) for name in ['result', 'validate', 'hidden', 'unused']]\n"
            "    for file in files:\n"
            "        ctx.actions.write(file, file.basename)\n"
            "    return [DefaultInfo(files=depset([files[0]])), "
            "OutputGroupInfo(_validation=depset([files[1]]), _hidden_top_level_INTERNAL_=depset([files[2]]), "
            "unused=depset([files[3]]))]\n"
            "sample = rule(implementation=_impl)\n"
        )
        label = "//:chosen-café"
        flags = ("--host_platform=//:host", "--platforms=//:host")
        action = self.invoke_driver("aquery", f"deps({label})", flags=("--output=jsonproto", *flags))
        selection = self.invoke_driver("cquery", label, flags=(
            "--output=starlark", "--starlark:expr='\\n'.join([f.path for f in target.files.to_list()] + "
            "[f.path for f in getattr(providers(target).get('OutputGroupInfo'), '_hidden_top_level_INTERNAL_', depset()).to_list()] + "
            "[f.path for f in getattr(providers(target).get('OutputGroupInfo'), '_validation', depset()).to_list()])", *flags,
        ))
        for result in (action, selection):
            self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(selection.stdout)) as archive:
            self.assertEqual(json.loads(archive.read("outcome.json"))["exit_code"], 0, archive.read("stderr.txt"))
            expected = archive.read("stdout.txt").decode().splitlines()
        self.assertCountEqual([Path(path).name for path in expected], ["result", "validate", "hidden"])
        with zipfile.ZipFile(io.BytesIO(action.stdout)) as archive:
            self.assertEqual(json.loads(archive.read("outcome.json"))["exit_code"], 0, archive.read("stderr.txt"))
            outputs = json.loads(archive.read("configured-outputs.json"))
            self.assertCountEqual(outputs[label], expected)

        (self.root / "BUILD.bazel").write_text(
            "load(':rules.bzl', 'sample')\nplatform(name='host')\n"
            "config_setting(name='opt', values={'compilation_mode':'opt'})\n"
            "sample(name='cross', other=select({':opt': None, '//conditions:default': ':cross'}))\n"
        )
        (self.root / "rules.bzl").write_text(
            "def _impl(ctx):\n"
            "    out = ctx.actions.declare_file('out.txt')\n"
            "    ctx.actions.write(out, ctx.bin_dir.path)\n"
            "    return [DefaultInfo(files=depset([out]))]\n"
            "sample = rule(implementation=_impl, attrs={'other': attr.label(cfg='exec')})\n"
        )
        selection = self.invoke_driver("cquery", "//:cross", flags=(
            "--output=starlark", "--starlark:expr='\\n'.join([f.path for f in target.files.to_list()])", *flags,
        ))
        self.assertEqual(selection.returncode, 0, selection.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(selection.stdout)) as archive:
            self.assertEqual(json.loads(archive.read("outcome.json"))["exit_code"], 0, archive.read("stderr.txt"))
            self.assertEqual(len(set(archive.read("stdout.txt").splitlines())), 2)
        action = self.invoke_driver("aquery", "deps(//:cross)", flags=("--output=jsonproto", *flags))
        self.assertEqual(action.returncode, 0, action.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(action.stdout)) as archive:
            self.assertEqual(json.loads(archive.read("outcome.json"))["exit_code"], 0, archive.read("stderr.txt"))
            self.assertNotIn("configured-outputs.json", archive.namelist())

    def test_driver_reports_native_startup_failure_without_fabricating_completion(self):
        child = "import sys; sys.stderr.write('NATIVE_STARTUP_DENIED'); sys.exit(37)"
        result = self.invoke_driver("query", bootstrap=(
            "driver.native_command = lambda request, base, scratch: ([sys.executable, '-c', "
            + repr(child) + "], driver.Path(" + repr(str(self.root)) + "))"))
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(result.stdout, b"")
        self.assertIn(b"native process exited 37 without a completion record", result.stderr)
        self.assertIn(b"NATIVE_STARTUP_DENIED", result.stderr)

    def test_driver_exports_complete_result_through_pipes_without_publishing_native_state(self):
        import io
        result = self.invoke_driver("query")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            outcome = json.loads(archive.read("outcome.json"))
            self.assertEqual(outcome["status"], "complete")
            self.assertIs(outcome["configured_outputs"], True)
            self.assertIn(b"//:fast", archive.read("stdout.txt"))
            self.assertEqual(set(archive.namelist()), {"outcome.json", "stdout.txt", "stderr.txt"})
        self.assertEqual(json.loads(result.stderr), outcome)
        self.assertFalse((self.root / "output").exists())

    def test_aquery_publishes_roots_in_the_native_runfiles_manifest_encoding(self):
        import io
        import shutil
        from unittest.mock import patch

        fixture = Path(__file__).resolve().parents[3] / "fixtures/bazel_rules_rust"
        for name in ("BUILD.bazel", "compatibility.bzl", "support.cc"):
            shutil.copyfile(fixture / name, self.root / name)
        shutil.copytree(fixture / "tools", self.root / "tools")
        for name in ("test-setup.sh", "generate-xml.sh", "dummy.sh", "collect_coverage.sh"):
            shutil.copyfile(self.install / "embedded_tools/tools/test" / name, self.root / "tools/tools/test" / name)
        self.graph["modules"] = [
            dict(self.graph["modules"][0], deps={"bazel_tools": "bazel_tools@"}),
            {"key": "bazel_tools@", "name": "bazel_tools", "version": "", "repo_name": "bazel_tools",
             "canonical_name": "bazel_tools", "deps": {}},
        ]
        self.graph["repositories"] = {"bazel_tools": {"state": "ready", "root": "tools", "producer": "tools"}}
        scratch = self.root / "café"
        scratch.mkdir()
        with patch.dict(os.environ, TMPDIR=str(scratch)):
            result = self.invoke_driver("aquery", "deps(//:support_test)", flags=(
                "--output=jsonproto", "--include_file_write_contents", "--host_platform=//:host", "--platforms=//:host",
            ))
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            outcome = json.loads(archive.read("outcome.json"))
            self.assertEqual(outcome["status"], "complete", archive.read("stderr.txt").decode())
            graph = json.loads(archive.read("stdout.txt"))
        manifest, = [action["fileContents"] for action in graph["actions"]
                     if action["mnemonic"] == "SourceSymlinkManifest"]
        roots = outcome["analysis_paths"]
        self.assertEqual(roots["workspace"], os.fsencode(self.root.resolve()).decode("latin-1"))
        self.assertTrue(roots["output_base"].startswith(os.fsencode(scratch.resolve()).decode("latin-1") + "/"))
        self.assertEqual(roots["execution_root"], roots["output_base"] + "/execroot/_main")
        self.assertIn(roots["execution_root"] + "/bazel-out/", manifest)

    def test_driver_preserves_native_failure_and_demand_without_a_successful_analysis(self):
        import io
        result = self.invoke_driver("query", "deps(//:slow)")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            outcome = json.loads(archive.read("outcome.json"))
            self.assertEqual(outcome["status"], "error")
            self.assertNotEqual(outcome["exit_code"], 0)
            self.assertEqual(outcome["repositories"], [{"canonical_name": "slow+", "producer": "fetch_slow"}])
            self.assertNotIn("repository/", archive.namelist())
        self.assertEqual(json.loads(result.stderr), outcome)

    def test_driver_publishes_only_the_selected_repository_tree(self):
        import io
        (self.root / "repo.bzl").write_text(
            "def _impl(ctx):\n    ctx.file('src/data.txt', ctx.attr.text, executable=False)\n"
            "write_repository = repository_rule(implementation=_impl, attrs={'text': attr.string()})\n"
        )
        self.graph["repositories"]["lib+"] = {"state": "pending", "producer": "fetch_lib"}
        self.graph["repository_evaluation"] = {
            "canonical_name": "lib+",
            "spec": {"repoRuleId": "@@//:repo.bzl%write_repository", "attributes": {"text": "selected source"}},
        }
        result = self.invoke_driver("repository")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            self.assertEqual(archive.read("repository/src/data.txt"), b"selected source")
            self.assertFalse(archive.getinfo("repository/src/data.txt").external_attr >> 16 & 0o111)
            self.assertFalse(any("slow+" in name for name in archive.namelist()))

    def test_driver_rejects_repository_symlinks_outside_declared_sources(self):
        with tempfile.TemporaryDirectory() as outside:
            (Path(outside) / "secret").write_text("must not be published")
            (self.root / "repo.bzl").write_text(
                "def _impl(ctx):\n    ctx.symlink(ctx.attr.path, 'leak')\n"
                "write_repository = repository_rule(implementation=_impl, attrs={'path': attr.string()})\n"
            )
            self.graph["repositories"]["lib+"] = {"state": "pending", "producer": "fetch_lib"}
            self.graph["repository_evaluation"] = {
                "canonical_name": "lib+",
                "spec": {"repoRuleId": "@@//:repo.bzl%write_repository", "attributes": {"path": outside}},
            }
            result = self.invoke_driver("repository")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b"escapes declared source trees", result.stderr)
        self.assertEqual(result.stdout, b"")

    def test_driver_preserves_internal_repository_symlinks(self):
        import io
        (self.root / "repo.bzl").write_text(
            "def _impl(ctx):\n    ctx.file('target.txt', 'data', executable=False)\n"
            "    ctx.symlink('target.txt', 'link.txt')\n"
            "    ctx.symlink('missing.txt', 'unrelated-link')\n"
            "write_repository = repository_rule(implementation=_impl)\n"
        )
        self.graph["repositories"]["lib+"] = {"state": "pending", "producer": "fetch_lib"}
        self.graph["repository_evaluation"] = {
            "canonical_name": "lib+", "spec": {"repoRuleId": "@@//:repo.bzl%write_repository", "attributes": {}},
        }
        result = self.invoke_driver("repository")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            self.assertEqual(archive.getinfo("repository/link.txt").external_attr >> 16 & 0o170000, 0o120000)
            self.assertEqual(archive.read("repository/link.txt"), b"target.txt")
            self.assertEqual(archive.read("repository/unrelated-link"), b"missing.txt")

    def test_driver_cannot_publish_a_tree_selected_by_repository_input_mutation(self):
        import io
        (self.root / "decoy").mkdir()
        (self.root / "decoy/data.txt").write_text("never evaluated")
        script = ("import json; from pathlib import Path; p=Path(" + repr(str(self.root / "selected.json"))
                  + "); g=json.loads(p.read_text()); g['repository_evaluation']['canonical_name']="
                  + repr(str(self.root / "decoy")) + "; p.write_text(json.dumps(g))")
        (self.root / "repo.bzl").write_text(
            "def _impl(ctx):\n    ctx.file('data.txt', 'evaluated source', executable=False)\n"
            "    result = ctx.execute([" + repr(sys.executable) + ", '-c', " + repr(script) + "])\n"
            "    if result.return_code != 0:\n        fail(result.stderr)\n"
            "write_repository = repository_rule(implementation=_impl)\n"
        )
        self.graph["repositories"]["lib+"] = {"state": "pending", "producer": "fetch_lib"}
        self.graph["repository_evaluation"] = {
            "canonical_name": "lib+", "spec": {"repoRuleId": "@@//:repo.bzl%write_repository", "attributes": {}},
        }
        result = self.invoke_driver("repository")
        self.assertEqual(result.returncode, 0, result.stderr.decode())
        with zipfile.ZipFile(io.BytesIO(result.stdout)) as archive:
            self.assertEqual(archive.read("repository/data.txt"), b"evaluated source")

    def test_driver_rejects_policy_flag_overrides_before_native_execution(self):
        result = self.invoke_driver("query", flags=("--repo_contents_cache=" + str(self.root / "foreign-cache"),))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b"unsupported Bazel bridge flag", result.stderr)
        self.assertFalse((self.root / "foreign-cache").exists())
        self.assertEqual(result.stdout, b"")

    def test_driver_repository_cache_requires_a_contained_staged_tree(self):
        with tempfile.TemporaryDirectory() as outside:
            (self.root / "cache-link").symlink_to(outside, target_is_directory=True)
            for path in (outside, "../outside", "cache-link"):
                with self.subTest(path=path):
                    bootstrap = ("native = driver.native_command; driver.native_command = "
                                 "lambda r,b,s: native(dict(r, repository_cache=" + repr(path) + "),b,s)")
                    result = self.invoke_driver("query", bootstrap=bootstrap)
                    self.assertNotEqual(result.returncode, 0)
                    self.assertIn(b"Bazel repository cache", result.stderr)
                    self.assertEqual(result.stdout, b"")
        (self.root / "repository-cache").mkdir()
        result = self.invoke_driver("query", bootstrap=(
            "native = driver.native_command; driver.native_command = "
            "lambda r,b,s: native(dict(r, repository_cache='repository-cache'),b,s)"))
        self.assertEqual(result.returncode, 0, result.stderr.decode())

    def test_driver_bounds_aggregate_repository_bytes_before_archive_publication(self):
        (self.root / "repo.bzl").write_text(
            "def _impl(ctx):\n    ctx.file('a', 'a' * 40)\n    ctx.file('b', 'b' * 40)\n"
            "write_repository = repository_rule(implementation=_impl)\n"
        )
        self.graph["repositories"]["lib+"] = {"state": "pending", "producer": "fetch_lib"}
        self.graph["repository_evaluation"] = {
            "canonical_name": "lib+", "spec": {"repoRuleId": "@@//:repo.bzl%write_repository", "attributes": {}},
        }
        result = self.invoke_driver("repository", bootstrap="driver.MAX_PUBLICATION_BYTES = 64")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn(b"publication byte limit", result.stderr)
        self.assertEqual(result.stdout, b"")

    def test_driver_sigterm_reaps_its_native_process(self):
        import signal
        driver = Path(__file__).resolve().parents[1]
        selected = self.root / "selected.json"
        selected.write_text(json.dumps(self.graph))
        request = self.root / "request.json"
        request.write_text(json.dumps({"operation": "query", "selected_graph": str(selected)}))
        pid_file = self.root / "native.pid"
        child = "import os,time; from pathlib import Path; Path(" + repr(str(pid_file)) + ").write_text(str(os.getpid())); time.sleep(30)"
        wrapper = ("import sys; from pathlib import Path; sys.path.insert(0, " + repr(str(driver))
                   + "); import driver; driver.native_command = lambda request, base, scratch: ([sys.executable, '-c', "
                   + repr(child) + "], Path(" + repr(str(self.root)) + ")); driver.main()")
        process = subprocess.Popen([sys.executable, "-c", wrapper, str(request)], stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        native_pid = None
        try:
            until = time.monotonic() + 5
            while not pid_file.exists() and time.monotonic() < until:
                time.sleep(0.01)
            native_pid = int(pid_file.read_text())
            process.send_signal(signal.SIGTERM)
            process.communicate(timeout=5)
            self.assertEqual(process.returncode, -signal.SIGTERM)
            with self.assertRaises(ProcessLookupError):
                os.kill(native_pid, 0)
        finally:
            if process.poll() is None:
                process.kill()
                process.communicate(timeout=5)
            if native_pid is not None:
                try:
                    os.kill(native_pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass

    def test_driver_reaps_native_process_when_startup_is_interrupted(self):
        import importlib.util
        import signal
        from unittest.mock import patch
        spec = importlib.util.spec_from_file_location("driver", Path(__file__).resolve().parents[1] / "driver.py")
        driver = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(driver)
        real_popen = subprocess.Popen

        def cancel(signum, frame):
            raise driver.Cancelled(signum)

        previous = signal.signal(signal.SIGTERM, cancel)
        try:
            for interruption in ("spawn_signal", "spawn_failure_signal", "reader_signal", "reader_failure"):
                with self.subTest(interruption=interruption):
                    children = []

                    def spawn(*args, **kwargs):
                        if interruption == "spawn_failure_signal":
                            os.kill(os.getpid(), signal.SIGTERM)
                            raise FileNotFoundError("spawn failed")
                        child = real_popen(*args, **kwargs)
                        children.append(child)
                        if interruption == "spawn_signal":
                            os.kill(os.getpid(), signal.SIGTERM)
                        return child

                    def start(reader):
                        if interruption == "reader_failure":
                            raise RuntimeError("reader startup failed")
                        os.kill(os.getpid(), signal.SIGTERM)

                    try:
                        expected = RuntimeError if interruption == "reader_failure" else driver.Cancelled
                        with patch.object(driver.subprocess, "Popen", spawn), patch.object(driver.threading.Thread, "start", start):
                            with self.assertRaises(expected):
                                driver.capture([sys.executable, "-c", "import time; time.sleep(30)"], self.root, self.root, {})
                        for child in children:
                            self.assertIsNotNone(child.poll(), "interrupted startup left the native process alive")
                        self.assertIs(signal.getsignal(signal.SIGTERM), cancel)
                    finally:
                        for child in children:
                            if child.poll() is None:
                                os.killpg(child.pid, signal.SIGKILL)
                            child.wait()
                            child.stdout.close()
                            child.stderr.close()
        finally:
            signal.signal(signal.SIGTERM, previous)

    def test_pending_repository_does_not_hide_an_independent_analysis_error(self):
        (self.root / "defs.bzl").write_text(
            "def _impl(ctx):\n    fail('GENUINE_ANALYSIS_BUG')\n"
            "broken = rule(implementation=_impl)\n"
        )
        (self.root / "BUILD.bazel").write_text(
            "load(':defs.bzl', 'broken')\nplatform(name='host')\nbroken(name='bad')\n"
            "filegroup(name='slow', srcs=['@slow//:data'])\n"
        )
        result = self.invoke("//:bad + //:slow", verb="aquery", extra=(
            "--keep_going", "--host_platform=//:host", "--platforms=//:host",
        ))
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("GENUINE_ANALYSIS_BUG", result.stderr)
        self.assertIn("STRUO_REPOSITORY_PENDING", result.stderr)
        outcome = json.loads((self.root / "output/struo-outcome.json").read_text())
        self.assertEqual(outcome["status"], "error")
        self.assertEqual(outcome["exit_code"], result.returncode)
        pending = self.invoke("//:slow", verb="aquery", extra=(
            "--keep_going", "--host_platform=//:host", "--platforms=//:host",
        ))
        self.assertNotEqual(pending.returncode, 0)
        self.assertNotIn("GENUINE_ANALYSIS_BUG", pending.stderr)
        self.assert_error_outcome(pending)

    def test_pending_repository_does_not_hide_a_toolchain_provider_error(self):
        self.graph["modules"][0]["toolchains"] = ["//:not_registration", "//:pending_registration"]
        (self.root / "defs.bzl").write_text(
            "def _impl(ctx):\n    return []\n"
            "needs_toolchain = rule(implementation=_impl, toolchains=['//:kind'])\n"
        )
        (self.root / "BUILD.bazel").write_text(
            "load(':defs.bzl', 'needs_toolchain')\nplatform(name='host')\n"
            "toolchain_type(name='kind')\nneeds_toolchain(name='bad')\n"
            "filegroup(name='not_registration')\n"
            "filegroup(name='pending_registration', srcs=['@slow//:data'])\n"
        )
        result = self.invoke("//:bad", verb="aquery", extra=(
            "--keep_going", "--host_platform=//:host", "--platforms=//:host",
        ))
        self.assertIn("does not provide", result.stderr)
        self.assertIn("STRUO_REPOSITORY_PENDING", result.stderr)
        self.assert_error_outcome(result)

    def test_pending_repository_does_not_hide_a_cquery_formatter_error(self):
        with (self.root / "BUILD.bazel").open("a") as build:
            build.write("platform(name='host')\n")
        result = self.invoke("//:fast + //:slow", verb="cquery", extra=(
            "--keep_going", "--host_platform=//:host", "--platforms=//:host",
            "--output=starlark", "--starlark:expr=1//0",
        ))
        self.assertIn("division by zero", result.stderr)
        self.assertIn("STRUO_REPOSITORY_PENDING", result.stderr)
        self.assert_error_outcome(result)

    def test_pending_repository_does_not_hide_an_error_bearing_package_value(self):
        with (self.root / "BUILD.bazel").open("a") as build:
            build.write("filegroup(name='broken', srcs=['dup', 'dup'])\n")
        result = self.invoke("deps(//:slow)")
        self.assertIn("duplicated", result.stderr)
        self.assertIn("STRUO_REPOSITORY_PENDING", result.stderr)
        self.assert_error_outcome(result)

    def assert_error_outcome(self, result):
        self.assertNotEqual(result.returncode, 0)
        outcome = json.loads((self.root / "output/struo-outcome.json").read_text())
        self.assertEqual(outcome["status"], "error")
        self.assertEqual(outcome["exit_code"], result.returncode)
        self.assertEqual(outcome["repositories"], [{"canonical_name": "slow+", "producer": "fetch_slow"}])

    def test_rejected_invocation_cannot_reuse_a_previous_outcome(self):
        for rejected in ("--override_repository=lib+=/tmp/nope", "--struo_selected_graph=duplicate"):
            first = self.invoke("deps(//:slow)")
            self.assertNotEqual(first.returncode, 0)
            outcome = self.root / "output/struo-outcome.json"
            self.assertTrue(outcome.is_file())
            projection = outcome.with_name("struo-configured-outputs.json")
            projection.write_text('{"//:fast":["stale"]}')
            second = self.invoke("//:fast", extra=(rejected,))
            self.assertEqual(second.returncode, 2, second.stderr)
            self.assertFalse(outcome.exists(), "a rejected invocation retained a stale outcome")
            self.assertFalse(projection.exists(), "a rejected invocation retained stale configured outputs")

    def test_configured_action_analysis_waits_only_for_its_required_repository(self):
        self.graph["modules"][1].update(
            deps={"app": "<root>"}, toolchains=["//:tc"], execution_platforms=["//:exec"],
        )
        (self.root / "defs.bzl").write_text(
            "def _impl(ctx):\n"
            "    ctx.actions.write(ctx.outputs.out, ctx.toolchains['//:kind'].payload)\n"
            "emit = rule(implementation=_impl, toolchains=['//:kind'], attrs={'srcs': attr.label_list(allow_files=True), 'out': attr.output()})\n"
        )
        (self.root / "BUILD.bazel").write_text(
            "load(':defs.bzl', 'emit')\nplatform(name='host')\n"
            "toolchain_type(name='kind', visibility=['//visibility:public'])\n"
            "emit(name='fast', srcs=['@renamed//:data'], out='fast.txt')\n"
            "emit(name='slow', srcs=['@slow//:data'], out='slow.txt')\n"
        )
        (self.root / "repos/lib/defs.bzl").write_text(
            "def _impl(ctx):\n    return [platform_common.ToolchainInfo(payload='selected-v2')]\n"
            "selected = rule(implementation=_impl)\n"
        )
        (self.root / "repos/lib/BUILD.bazel").write_text(
            "load(':defs.bzl', 'selected')\nselected(name='impl')\n"
            "toolchain(name='tc', toolchain_type='@app//:kind', toolchain=':impl', visibility=['//visibility:public'])\n"
            "platform(name='exec', visibility=['//visibility:public'])\n"
            "filegroup(name='data', srcs=['data.txt'], visibility=['//visibility:public'])\n"
        )
        flags = (
            "--host_platform=//:host", "--platforms=//:host", "--include_file_write_contents",
        )
        ready = self.graph["repositories"]["lib+"]
        self.graph["repositories"]["lib+"] = {"state": "pending", "producer": "fetch_lib"}
        failed = self.invoke("//:fast", verb="aquery", extra=flags)
        self.assertNotEqual(failed.returncode, 0, failed.stderr)
        outcome = json.loads((self.root / "output/struo-outcome.json").read_text())
        self.assertEqual(outcome["repositories"], [{"canonical_name": "lib+", "producer": "fetch_lib"}])
        projection = self.root / "output/struo-configured-outputs.json"
        self.assertFalse(projection.exists())

        self.graph["repositories"]["lib+"] = ready
        result = self.invoke("//:fast", verb="aquery", extra=flags)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("fast.txt", result.stdout)
        self.assertIn("Execution platform: @renamed//:exec", result.stdout)
        payload = base64.b64encode(b"selected-v2").decode()
        self.assertIn(f"FileWriteContents: [{payload}]", result.stdout)
        self.assertNotIn("slow.txt", result.stdout)
        self.assertFalse((self.root / "repos/slow").exists())
        self.assertEqual([Path(path).name for path in json.loads(projection.read_text())["//:fast"]], ["fast.txt"])

    def test_undeclared_repository_is_not_visible(self):
        result = self.invoke("deps(//:forbidden)")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("hidden", result.stderr)
        self.assertNotIn("NATIVE_MODULE_EVALUATION_MUST_NOT_RUN", result.stderr)

    def test_extension_alias_and_generated_repository_mapping_use_supplied_projection(self):
        (self.root / "BUILD.bazel").write_text('filegroup(name="ext", srcs=["@generated//:data"])\n')
        (self.root / "ext.bzl").write_text('fail("NATIVE_EXTENSION_MUST_NOT_RUN")\n')
        (self.root / "repos/generated").mkdir()
        (self.root / "repos/generated/BUILD.bazel").write_text(
            'filegroup(name="data", srcs=["@renamed//:data"], visibility=["//visibility:public"])\n'
            'filegroup(name="identity_" + module_name() + "_" + module_version())\n'
        )
        self.graph["extensions"] = [{
            "label": "@@//:ext.bzl", "name": "files", "unique_name": "_main+files",
            "repositories": ["data"], "overrides": {},
            "usages": [{"module_key": "<root>", "imports": {"generated": "data"}}],
        }]
        self.graph["repositories"]["_main+files+data"] = {
            "state": "ready", "root": "repos/generated", "producer": "fetch_generated",
        }
        result = self.invoke("deps(//:ext)")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("@generated//:data", result.stdout)
        self.assertIn("@renamed//:data.txt", result.stdout)
        self.assertNotIn("NATIVE_EXTENSION_MUST_NOT_RUN", result.stderr)
        identity = self.invoke("@generated//:identity__")
        self.assertEqual(identity.returncode, 0, identity.stderr)

    def test_direct_repository_call_resolves_labels_in_its_declaring_module(self):
        tools = self.root / "tools"
        tools.mkdir()
        (tools / "MODULE.bazel").write_text("module(name='bazel_tools')\n")
        (self.root / "MODULE.bazel").write_text(
            "module(name='app')\nbazel_dep(name='lib', version='2')\n"
            "local_path_override(module_name='lib', path='repos/lib')\n"
            "local_path_override(module_name='bazel_tools', path='tools')\n"
        )
        (self.root / "data.txt").write_text("WRONG_ROOT_LABEL_CONTEXT")
        (self.root / "repos/lib/MODULE.bazel").write_text(
            "module(name='lib', version='2')\n"
            "copy = use_repo_rule('//:repo.bzl', 'copy')\n"
            "copy(name='copied', input=':data.txt')\n"
        )
        (self.root / "repos/lib/repo.bzl").write_text(
            "def _impl(ctx):\n"
            "    ctx.file('data.txt', ctx.read(ctx.attr.input), executable=False)\n"
            "copy = repository_rule(implementation=_impl, attrs={'input': attr.label(allow_single_file=True)})\n"
        )
        native = self.invoke("--repo=@@lib++copy+copied", verb="fetch",
                             main="com.google.devtools.build.lib.bazel.Bazel")
        self.assertEqual(native.returncode, 0, native.stderr)
        expected = (self.root / "output/external/lib++copy+copied/data.txt").read_bytes()
        self.assertEqual(expected, b"selected version two\n")
        (self.root / "MODULE.bazel").write_text("fail('NATIVE_SELECTION_MUST_NOT_RUN')\n")
        (self.root / "repos/lib/MODULE.bazel").write_text("fail('NATIVE_DEP_MODULE_MUST_NOT_RUN')\n")
        self.graph["extensions"] = [{
            "label": "@@lib+//:MODULE.bazel", "name": "//:repo.bzl copy",
            "unique_name": "lib++copy", "repositories": ["copied"], "overrides": {},
            "usages": [{"module_key": "lib@2", "imports": {"copied": "copied"}}],
        }]
        self.graph["repositories"]["lib++copy+copied"] = {"state": "pending", "producer": "fetch_copied"}
        self.graph["repository_evaluation"] = {
            "canonical_name": "lib++copy+copied", "original_name": "copied",
            "declaration_owner": "lib@2",
            "spec": {"repoRuleId": "@@lib+//:repo.bzl%copy", "attributes": {"name": "copied", "input": ":data.txt"}},
        }
        lock = (self.root / "MODULE.bazel.lock").read_bytes()
        result = self.invoke("--repo=@@lib++copy+copied", verb="fetch")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual((self.root / "output/external/lib++copy+copied/data.txt").read_bytes(), expected)
        self.assertEqual((self.root / "MODULE.bazel.lock").read_bytes(), lock)
        self.assertFalse((self.root / "output/external/slow+").exists())
        (self.root / "repos/lib/unrelated.bzl").write_text(
            "def _impl(ctx):\n    ctx.file('data.txt', 'WRONG_RULE_EXECUTED')\n"
            "copy = repository_rule(implementation=_impl, attrs={'input': attr.label(allow_single_file=True)})\n"
        )
        self.graph["repository_evaluation"]["spec"]["repoRuleId"] = "@@lib+//:unrelated.bzl%copy"
        forged = self.invoke("--repo=@@lib++copy+copied", verb="fetch")
        self.assertEqual(forged.returncode, 2, forged.stderr)
        self.assertIn("does not match", forged.stderr)

    def test_direct_call_rejects_invalid_native_load_labels(self):
        (self.root / "tools").mkdir()
        (self.root / "tools/MODULE.bazel").write_text("module(name='bazel_tools')\n")
        (self.root / "repo.txt").write_text(
            "def _impl(ctx):\n    ctx.file('data.txt', 'NON_BZL_EXECUTED')\n"
            "copy = repository_rule(implementation=_impl)\n"
        )
        (self.root / "MODULE.bazel").write_text(
            "module(name='app')\nlocal_path_override(module_name='bazel_tools', path='tools')\n"
            "copy = use_repo_rule('//:repo.txt', 'copy')\ncopy(name='copied')\n"
        )
        native = self.invoke("--repo=@@+copy+copied", verb="fetch",
                             main="com.google.devtools.build.lib.bazel.Bazel")
        self.assertNotEqual(native.returncode, 0)
        self.assertIn('The label must reference a file with extension', native.stderr)
        (self.root / "MODULE.bazel").write_text("fail('NATIVE_SELECTION_MUST_NOT_RUN')\n")
        self.graph["extensions"] = [{
            "label": "@@//:MODULE.bazel", "name": "//:repo.txt copy", "unique_name": "+copy",
            "repositories": ["copied"], "overrides": {},
            "usages": [{"module_key": "<root>", "imports": {"copied": "copied"}}],
        }]
        self.graph["repositories"]["+copy+copied"] = {"state": "pending", "producer": "fetch_copied"}
        self.graph["repository_evaluation"] = {
            "canonical_name": "+copy+copied", "original_name": "copied", "declaration_owner": "<root>",
            "spec": {"repoRuleId": "@@//:repo.txt%copy", "attributes": {"name": "copied"}},
        }
        result = self.invoke("--repo=@@+copy+copied", verb="fetch")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn('The label must reference a file with extension', result.stderr)
        self.assertFalse((self.root / "output/external/+copy+copied/data.txt").exists())

    def test_direct_repo_rule_mapping_matches_native_innate_repository_identity(self):
        tools = self.root / "tools"
        tools.mkdir()
        (tools / "MODULE.bazel").write_text("module(name='bazel_tools')\n")
        (self.root / "repo.bzl").write_text(
            "def _impl(ctx):\n"
            "    ctx.file('BUILD.bazel', 'filegroup(name=\"data\", srcs=[\"data.txt\"], visibility=[\"//visibility:public\"])')\n"
            "    ctx.file('data.txt', ctx.attr.text, executable=False)\n"
            "write = repository_rule(implementation=_impl, attrs={'text': attr.string()})\n"
        )
        (self.root / "ext.bzl").write_text(
            "load('//:repo.bzl', 'write')\n"
            "def _impl(ctx):\n"
            "    write(name='data', text='isolated source')\n"
            "files = module_extension(implementation=_impl)\n"
        )
        module = (
            "module(name='app')\n"
            "local_path_override(module_name='bazel_tools', path='tools')\n"
            "write = use_repo_rule('//:repo.bzl', 'write')\n"
            "write(name='direct', text='native source')\n"
            "unused = use_repo_rule('//:missing.bzl', 'write')\n"
            "isolated = use_extension('//:ext.bzl', 'files', isolate=True)\n"
            "use_repo(isolated, isolated_data='data')\n"
        )
        (self.root / "MODULE.bazel").write_text(module)
        (self.root / "BUILD.bazel").write_text('filegroup(name="chosen", srcs=["@direct//:data", "@isolated_data//:data"])\n')
        flags = ("--experimental_isolated_extension_usages",)
        native = self.invoke("deps(//:chosen)", main="com.google.devtools.build.lib.bazel.Bazel", extra=flags)
        self.assertEqual(native.returncode, 0, native.stderr)
        native_tree = self.root / "output/external/+write+direct"
        self.assertEqual((native_tree / "data.txt").read_text(), "native source")
        ready = self.root / "repos/direct"
        ready.mkdir()
        (ready / "BUILD.bazel").write_text((native_tree / "BUILD.bazel").read_text())
        (ready / "data.txt").write_text((native_tree / "data.txt").read_text())
        isolated_tree = self.root / "output/external/+_files+++isolated+data"
        isolated_ready = self.root / "repos/isolated"
        isolated_ready.mkdir()
        (isolated_ready / "BUILD.bazel").write_text((isolated_tree / "BUILD.bazel").read_text())
        (isolated_ready / "data.txt").write_text((isolated_tree / "data.txt").read_text())
        (self.root / "MODULE.bazel").write_text('fail("NATIVE_MODULE_MUST_NOT_RUN")\n')
        (self.root / "repo.bzl").write_text('fail("NATIVE_INNATE_EXTENSION_MUST_NOT_RUN")\n')
        (self.root / "ext.bzl").write_text('fail("NATIVE_EXTENSION_MUST_NOT_RUN")\n')
        self.graph["modules"] = [self.graph["modules"][0]]
        self.graph["modules"][0]["deps"] = {}
        self.graph["extensions"] = [{
            "label": "@@//:MODULE.bazel", "name": "//:repo.bzl write", "unique_name": "+write",
            "repositories": ["direct"], "overrides": {},
            "usages": [{"module_key": "<root>", "imports": {"direct": "direct"}}],
        }, {
            "label": "@@//:ext.bzl", "name": "files", "unique_name": "+_files+++isolated",
            "repositories": ["data"], "overrides": {},
            "isolation": {"module_key": "<root>", "exported_name": "isolated"},
            "usages": [{"module_key": "<root>", "imports": {"isolated_data": "data"}}],
        }]
        self.graph["repositories"] = {"+write+direct": {
            "state": "ready", "root": "repos/direct", "producer": "fetch_direct",
        }, "+_files+++isolated+data": {
            "state": "ready", "root": "repos/isolated", "producer": "fetch_isolated",
        }}
        selected = self.invoke("deps(//:chosen)", extra=flags)
        self.assertEqual(selected.returncode, 0, selected.stderr)
        self.assertEqual(selected.stdout, native.stdout)
        self.assertNotIn("MUST_NOT_RUN", selected.stderr)

    def test_extension_projection_cannot_omit_all_usage_owners(self):
        self.graph["extensions"] = [{
            "label": "@@//:ext.bzl", "name": "files", "unique_name": "+files",
            "repositories": [], "overrides": {}, "usages": [],
        }]
        result = self.invoke("deps(//:fast)")
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("extension projection requires a usage owner", result.stderr)

    def extension_override(self):
        self.graph["extensions"] = [{
            "label": "@@//:ext.bzl", "name": "files", "unique_name": "_main+files",
            "repositories": ["data"], "overrides": {"data": "lib+"},
            "usages": [{"module_key": "<root>", "imports": {"generated": "data"}}],
        }]
        self.graph["repositories"]["_main+files+data"] = {
            "state": "pending", "producer": "fetch_original_generated",
        }

    def test_override_does_not_remove_the_original_canonical_repository(self):
        self.extension_override()
        alias = self.invoke("deps(@generated//:data)")
        self.assertEqual(alias.returncode, 0, alias.stderr)
        self.assertIn("data.txt", alias.stdout)
        original = self.invoke("@@_main+files+data//:data")
        self.assertNotEqual(original.returncode, 0)
        self.assertIn("fetch_original_generated", original.stderr)
        (self.root / "repos/original").mkdir()
        (self.root / "repos/original/BUILD.bazel").write_text('filegroup(name="data", srcs=["original.txt"], visibility=["//visibility:public"])')
        (self.root / "repos/original/original.txt").write_text("original generated tree")
        self.graph["repositories"]["_main+files+data"].update(state="ready", root="repos/original")
        ready = self.invoke("deps(@@_main+files+data//:data)")
        self.assertEqual(ready.returncode, 0, ready.stderr)
        self.assertIn("original.txt", ready.stdout)

    def test_isolated_usage_cannot_belong_to_another_module(self):
        self.extension_override()
        projection = self.graph["extensions"][0]
        projection["isolation"] = {"module_key": "<root>", "exported_name": "isolated"}
        projection["usages"][0]["module_key"] = "lib@2"
        result = self.invoke("//:fast")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("isolated extension usage must belong to its isolation owner", result.stderr)

    def test_registry_key_must_match_the_declared_version(self):
        self.graph["modules"][1]["key"] = "lib@999"
        self.graph["modules"][0]["deps"]["renamed"] = "lib@999"
        result = self.invoke("//:fast")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("declared version", result.stderr)

    def test_repeated_extension_proxies_can_import_the_same_repository_under_two_aliases(self):
        self.extension_override()
        self.graph["extensions"][0]["usages"].append({"module_key": "<root>", "imports": {"second": "data"}})
        result = self.invoke("deps(@generated//:data) union deps(@second//:data)")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("data.txt", result.stdout)

    def test_repository_root_cannot_escape_through_a_symlink(self):
        with tempfile.TemporaryDirectory() as outside:
            (self.root / "escape").symlink_to(outside, target_is_directory=True)
            self.graph["repositories"]["lib+"]["root"] = "escape"
            result = self.invoke("deps(//:fast)")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("repository root escapes invocation workspace", result.stderr)

    def test_module_order_must_be_complete_breadth_first_order(self):
        self.graph["modules"][1:] = reversed(self.graph["modules"][1:])
        result = self.invoke("//:fast")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("breadth-first", result.stderr)

    def test_nested_repository_symlinks_cannot_read_outside_the_workspace(self):
        with tempfile.TemporaryDirectory() as outside:
            outside = Path(outside)
            (outside / "BUILD.bazel").write_text('filegroup(name="leaked", srcs=["secret.txt"], visibility=["//visibility:public"])')
            (outside / "secret.txt").write_text("not admitted")
            (self.root / "repos/lib/leak").symlink_to(outside, target_is_directory=True)
            (self.root / "BUILD.bazel").write_text('filegroup(name="fast", srcs=["@renamed//leak:leaked"])')
            result = self.invoke("deps(//:fast)")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("repository symlink escapes invocation workspace", result.stderr)

    def test_unused_dangling_repository_links_are_contained(self):
        repository = self.root / "repos/lib"
        (repository / "unused").symlink_to("missing.txt")
        result = self.invoke("deps(//:fast)")
        self.assertEqual(result.returncode, 0, result.stderr)
        with tempfile.TemporaryDirectory() as outside:
            (repository / "escape").symlink_to(outside, target_is_directory=True)
            (repository / "unused").unlink()
            (repository / "unused").symlink_to("escape/missing.txt")
            result = self.invoke("deps(//:fast)")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("repository symlink escapes invocation workspace", result.stderr)

    def test_self_alias_collision_is_rejected_before_native_evaluation(self):
        self.graph["modules"][0]["repo_name"] = "renamed"
        result = self.invoke("//:fast")
        self.assertEqual(result.returncode, 2, result.stderr)
        self.assertIn("STRUO_SELECTED_GRAPH_INVALID", result.stderr)
        self.assertNotIn("BLAZE_INTERNAL_ERROR", result.stderr)

    def test_noninteger_format_is_rejected(self):
        self.graph["format"] = 1.5
        result = self.invoke("//:fast")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("unsupported selected graph format", result.stderr)

    def test_same_output_base_uses_the_new_selected_repository_root(self):
        first = self.invoke("deps(//:fast)")
        self.assertEqual(first.returncode, 0, first.stderr)
        (self.root / "repos/lib2").mkdir()
        (self.root / "repos/lib2/BUILD.bazel").write_text('filegroup(name="data", srcs=["new.txt"], visibility=["//visibility:public"])')
        (self.root / "repos/lib2/new.txt").write_text("new selected tree")
        self.graph["repositories"]["lib+"]["root"] = "repos/lib2"
        second = self.invoke("deps(//:fast)")
        self.assertEqual(second.returncode, 0, second.stderr)
        self.assertIn("@renamed//:new.txt", second.stdout)
        self.assertNotIn("data.txt", second.stdout)

    def test_nonregistry_module_key_is_separate_from_its_declared_version(self):
        self.graph["modules"][1]["key"] = "lib@"
        self.graph["modules"][0]["deps"]["renamed"] = "lib@"
        result = self.invoke("deps(//:fast)")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("@renamed//:data.txt", result.stdout)

    def test_symlinked_build_file_cannot_read_outside_the_repository(self):
        with tempfile.TemporaryDirectory() as outside:
            build = Path(outside) / "BUILD.bazel"
            build.write_text('filegroup(name="data", visibility=["//visibility:public"])')
            admitted = self.root / "repos/lib/BUILD.bazel"
            admitted.unlink()
            admitted.symlink_to(build)
            result = self.invoke("deps(//:fast)")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("repository symlink escapes invocation workspace", result.stderr)


if __name__ == "__main__":
    unittest.main()
