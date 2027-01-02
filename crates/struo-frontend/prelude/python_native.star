def _python_project_inputs(ctx):
    excluded = ["**/" + name + "/**/*" for name in [".venv", "venv", ".tox", ".struo", ".git", ".pytest_cache", "__pycache__", "build", "dist", "node_modules"]]
    excluded.append("**/.git")
    patterns = _python_attr(ctx, "data", [])
    files = glob(patterns, exclude = excluded, ignore_files = [".gitignore"], ignore_symlinks = True)
    candidates = glob(patterns, exclude = excluded, ignore_files = [".gitignore"])
    root = workspace_root().rstrip("/")
    package = ctx["label"]["package"]
    tracked = _git_tracked_files(root + "/" + package if package else workspace_root())
    if tracked == None:
        fail("Cannot identify tracked Python inputs. Check that git status works in the workspace.")
    # The workspace glob can apply outer ignore rules unknown to a nested repo.
    visible = {path: True for path in candidates}
    ignored = [_glob_literal(path) for path in tracked if _package_relative(ctx, path) not in visible]
    if ignored:
        files = sorted(_unique(files + glob(ignored, exclude = excluded, ignore_symlinks = True)))
        candidates = _unique(candidates + glob(ignored, exclude = excluded))
    allowed = {path: True for path in files}
    links = {}
    for path in candidates:
        if path in allowed:
            continue
        # Only link to staged inputs, never to an ignored or external file.
        prefix = host_path_canonicalize(root).replace("\\", "/").rstrip("/") + "/"
        target = host_path_canonicalize(root + "/" + path).replace("\\", "/")
        if target.startswith(prefix) and target[len(prefix):] in allowed:
            links[path] = target[len(prefix):]
    return files, links

def _python_native_runner():
    return '''from importlib.metadata import distributions
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import venv


def run():
    uv, manifest, adapter, *args = sys.argv[1:]
    project = json.loads(Path(manifest).read_text(encoding="utf-8"))
    with tempfile.TemporaryDirectory() as tmp:
        if project.get("private_home"):
            home = Path(tmp) / "home"
            home.mkdir()
            os.environ["HOME"] = str(home)
            if os.name == "nt":
                os.environ["USERPROFILE"] = str(home)
        workspace = Path(tmp) / "workspace"
        source = workspace / project["root"] if project["root"] else None
        for path in project["files"]:
            relative = Path(path).resolve().relative_to(Path.cwd().resolve())
            destination = workspace / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(path, destination)
        for path, target in project["links"].items():
            destination = workspace / path
            destination.parent.mkdir(parents=True, exist_ok=True)
            destination.symlink_to(os.path.relpath(workspace / target, destination.parent))
        env = Path(tmp) / "venv"
        venv.EnvBuilder(with_pip=False).create(env)
        python = env / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
        site = Path(subprocess.check_output([python, "-I", "-c", "import sysconfig; print(sysconfig.get_path('purelib'))"], text=True).strip())
        imports = [Path(project["packages"]).absolute()] if project["packages"] else []
        if source and not project["build"]:
            imports[:0] = [source, source / "src"]
        (site / "struo.pth").write_text("\\n".join(map(str, imports)), encoding="utf-8")
        os.environ["VIRTUAL_ENV"] = str(env)
        os.environ["PATH"] = str(python.parent) + os.pathsep + os.environ.get("PATH", os.defpath)
        # The cached --target launchers point at the host interpreter, not this venv.
        if project["packages"]:
            for dist in distributions(path=[project["packages"]]):
                for entry in dist.entry_points.select(group="console_scripts"):
                    if not entry.name or Path(entry.name).name != entry.name:
                        raise ValueError("invalid console script name: " + entry.name)
                    script = python.parent / entry.name
                    if script.exists():
                        continue
                    launcher = f"#!{python}\\nfrom importlib.metadata import EntryPoint\\nraise SystemExit(EntryPoint({entry.name!r}, {entry.value!r}, 'console_scripts').load()())\\n"
                    script.write_text(launcher, encoding="utf-8")
                    script.chmod(0o755)
                    if os.name == "nt":
                        script.with_name(entry.name + ".cmd").write_text('@"%~dp0python.exe" "%~dpn0" %*\\n')
        if project["build"]:
            version = "0+unknown"
            archive = source / ".git_archival.txt"
            if archive.is_file():
                for line in archive.read_text(encoding="utf-8").splitlines():
                    key, _, value = line.partition(":")
                    tag = value.strip().removeprefix("v")
                    if key == "describe-name" and all(part.isdigit() for part in tag.split(".")):
                        version = tag
            subprocess.run([uv, "pip", "install", "--python", python, "--offline", "--no-cache", "--no-config",
                            "--no-python-downloads", "--no-build-isolation", "--no-deps", source], check=True,
                           env=dict(os.environ, SETUPTOOLS_SCM_PRETEND_VERSION=version))
        if source:
            args[:0] = ["--struo-workspace", workspace, project["root"]]
        return subprocess.call([python, adapter, *args])


raise SystemExit(run())
'''

def _python_unittest_runner():
    return '''def run_unittest(plugin, inventory, commands, prefix, workspace):
    import multiprocessing
    import shutil
    import tempfile
    from pathlib import Path

    seen = set()
    failed = False
    with tempfile.TemporaryDirectory() as tmp:
        for index, command in enumerate(commands):
            report = Path(tmp) / str(index)
            child = multiprocessing.get_context("spawn").Process(
                target=unittest_command, args=(plugin.target, plugin.selected, inventory, command, report, prefix))
            # The venv and installed scripts reference the staged path. Keep it
            # stable while giving each command a disposable copy of the tree.
            isolate = prefix or len(commands) > 1
            if isolate:
                tree = Path(workspace)
                original = tree.with_name("original")
                cwd = Path.cwd()
                os.chdir(tree.parent)
                tree.rename(original)
                shutil.copytree(original, tree, symlinks=True)
                os.chdir(cwd)
            child.start()
            child.join()
            if isolate:
                os.chdir(tree.parent)
                shutil.rmtree(tree)
                original.rename(tree)
                os.chdir(cwd)
            if child.exitcode or not report.exists():
                return child.exitcode or 1
            result = json.loads(report.read_text(encoding="utf-8"))
            for unit in result["inventory"]:
                if unit in seen:
                    raise ValueError("duplicate unittest id: " + unit)
                seen.add(unit)
                plugin.inventory.append(unit)
            plugin.items.update(result["items"])
            plugin.statuses.update(result["statuses"])
            plugin.attempts.update(result["attempts"])
            failed |= result["failed"]
    missing = {plugin.target + "::" + key for key in plugin.selected} - seen
    if missing:
        raise ValueError("requested test units were not collected: " + ", ".join(sorted(missing)))
    return int(failed)


def unittest_command(target, filters, inventory, command, report, prefix):
    import shlex
    import unittest
    from pathlib import Path

    home = report.with_suffix(".home")
    home.mkdir()
    os.environ["HOME"] = str(home)
    if os.name == "nt":
        os.environ["USERPROFILE"] = str(home)
    plugin = StruoPlugin(target, None, filters)

    class Loader(unittest.TestLoader):
        def discover(self, start_dir, pattern="test*.py", top_level_dir=None):
            for directory in (start_dir, top_level_dir):
                if directory and not Path(directory).resolve().is_relative_to(Path.cwd()):
                    raise ValueError("unittest discovery directory outside project: " + directory)
            return super().discover(start_dir, pattern, top_level_dir)

    class Collection(unittest.TestProgram):
        def runTests(self):
            pass  # Filter the discovered suite before running it.

    class Results(unittest.TextTestResult):
        def addSuccess(self, test):
            plugin.statuses[prefix + test.id()] = "passed"
            super().addSuccess(test)

    def cases(suite):
        for test in suite:
            if isinstance(test, unittest.TestSuite):
                yield from cases(test)
            else:
                yield test

    sys.path.insert(0, os.getcwd())
    loader = Loader()
    argv = [word for word in shlex.split(command)[2:] if word != "{posargs}"]
    program = Collection(module=None, argv=argv, testLoader=loader, exit=False)
    if loader.errors:
        raise RuntimeError("\\n".join(loader.errors))
    selected = []
    for test in cases(program.test):
        key = prefix + test.id()
        plugin.inventory.append(target + "::" + key)
        if not filters or key in filters:
            selected.append(test)
            plugin.items[key] = {"id": target + "::" + key, "name": key, "suite": test.__class__.__module__}
            plugin.statuses[key] = "skipped"
    if not plugin.inventory:
        print("unittest discovered no tests: " + command, file=sys.stderr)
        raise SystemExit(5)
    failed = False
    if selected and not inventory:
        suite = unittest.TestSuite(selected) if filters else program.test
        result = unittest.TextTestRunner(resultclass=Results, verbosity=program.verbosity, failfast=program.failfast).run(suite)
        failed = not result.wasSuccessful()
        for test, reason in result.errors + result.failures + [(t, "unexpected success") for t in result.unexpectedSuccesses]:
            key = prefix + getattr(test, "test_case", test).id()
            plugin.items.setdefault(key, {"id": plugin.target + "::" + key, "name": key, "suite": "unittest"})
            plugin.statuses[key] = "failed"
            plugin.attempts[key] = {"failure": {"message": reason[:4000]}}
    with report.open("w", encoding="utf-8") as file:
        json.dump(dict(inventory=plugin.inventory, items=plugin.items, statuses=plugin.statuses,
                       attempts=plugin.attempts, failed=failed), file)
'''
