def _pyproject_error(message):
    _diagnostic_fail("python.pyproject", "requirements", "pyproject.toml: " + message, "Declare static PyPI requirements in [project] or [dependency-groups], or set requirements on python_dependencies in struo.star.")

def _pyproject_groups(groups):
    normalized = {}
    budget = len(groups)
    for name, entries in groups.items():
        key = _pypi_name(name)
        if key in normalized or type(entries) != "list":
            _pyproject_error("Invalid or duplicate dependency group: " + name)
        normalized[key] = entries
        budget += len(entries)
    requirements = []
    pending = [name for name in ["dev", "test", "tests"] if name in normalized]
    done = {}
    active = {}
    # An exit record distinguishes cycles from two groups sharing an include.
    for _ in range(len(pending) + budget):
        if not pending:
            break
        name = pending.pop()
        if name.startswith("/"):
            active.pop(name[1:])
            done[name[1:]] = True
            continue
        if name in done:
            continue
        if name in active or name not in normalized:
            _pyproject_error("Cyclic or missing include-group: " + name)
        active[name] = True
        pending.append("/" + name)
        for item in normalized[name]:
            if type(item) == "string":
                requirements.append(item)
            elif type(item) == "dict" and len(item) == 1 and type(item.get("include-group")) == "string":
                pending.append(_pypi_name(item["include-group"]))
            else:
                _pyproject_error("Expected a requirement or include-group in " + name)
    return requirements

_PYPROJECT_TEST_FILES = ["requirements/tests.in", "requirements/tests.txt", "tests/requirements.txt", "test-requirements.in", "test-requirements.txt", "dev-requirements.txt"]

def _pyproject_file(ctx, name):
    path = workspace_root().rstrip("/") + "/" + _package_relative(ctx, name)
    return host_file_read(path) if host_file_exists(path) else None

def _pyproject_preferences(text):
    preferred = {}
    for entry in toml_decode(text).get("package", []) if text else []:
        if entry.get("source", {}).get("registry", "").rstrip("/") == "https://pypi.org/simple" and _pypi_version(entry.get("version", "")):
            preferred.setdefault(_pypi_name(entry["name"]), {})[entry["version"]] = {}
    return preferred

def _pyproject_requirements(document, environment, test_file):
    project = document.get("project", {})
    if "dependencies" in project.get("dynamic", []) or "optional-dependencies" in project.get("dynamic", []):
        _pyproject_error("Dynamic dependencies need a build backend.")
    if "dependencies" in document.get("tool", {}).get("poetry", {}) and "dependencies" not in project:
        _pyproject_error("Poetry-specific dependencies are not supported.")
    requirements = project.get("dependencies", [])
    optional = project.get("optional-dependencies", {})
    groups = document.get("dependency-groups", {})
    if type(requirements) != "list" or type(optional) != "dict" or type(groups) != "dict":
        _pyproject_error("Expected a dependencies list and dependency group tables.")
    extras = {}
    for name, entries in optional.items():
        key = _pypi_name(name)
        if key in extras:
            _pyproject_error("Duplicate normalized extra: " + key + ". Declare each extra only once.")
        if type(entries) != "list" or not all([type(entry) == "string" for entry in entries]):
            _pyproject_error("Expected a list of requirements for the extra " + name)
        extras[key] = entries
        if key in ["test", "tests", "testing"]:
            requirements = requirements + entries
    requirements = requirements + _pyproject_groups(groups)
    hatch = document.get("tool", {}).get("hatch", {}).get("envs", {}).get("test", {})
    requirements = requirements + hatch.get("dependencies", [])
    for line in test_file.splitlines():
        item = line.partition("#")[0].strip()
        # The staged build supplies the local project, never a registry copy.
        if item in [".", "file:.", "-e ."] or (item.endswith("@ file:.") and _pypi_name(item.partition("@")[0]) == _pypi_name(project.get("name", ""))):
            continue
        if item:
            requirements = requirements + [item]
    if document.get("build-system", {}).get("build-backend"):
        requirements = requirements + document["build-system"].get("requires", [])
    if not all([type(item) == "string" for item in requirements]):
        _pyproject_error("Expected a list of requirement strings.")
    if not project.get("name"):
        return sorted(_unique(requirements))
    local = _pypi_name(project["name"])
    pending = [(item, [], []) for item in requirements]
    resolved = {}
    for _ in range(len(extras) + 1):
        if not pending:
            break
        current = pending
        pending = []
        for item, inherited, chain in current:
            package, _, marker = item.partition(";")
            name, bracket, _ = package.partition("[")
            if bracket and _pypi_name(name) == local:
                requirement = _pypi_requirement(item, inherited = inherited, environment = environment)
                if requirement == None:
                    continue
                _, bounds, terms, requested = requirement
                if bounds:
                    version = project.get("version")
                    number = _pypi_version(version) if type(version) == "string" else None
                    if not number:
                        _pyproject_error("A local extra with a version constraint needs a numeric project version. Remove the constraint from " + item)
                    if not _pypi_matches(number, bounds):
                        _pyproject_error("Local version does not satisfy " + item)
                for extra in requested:
                    if extra in chain or extra not in extras:
                        _pyproject_error("Cyclic or missing local extra: " + extra)
                    pending.extend([(entry, terms, chain + [extra]) for entry in extras[extra]])
            elif inherited:
                terms = inherited + ([marker.strip()] if marker else [])
                resolved[package.strip() + "; " + " and ".join(["(" + term + ")" for term in terms])] = True
            else:
                resolved[item] = True
    return sorted(resolved)

def _pyproject_environment(spec):
    facts = [["python_full_version", ">=", "'3.11'"]]
    constraints = _pypi_constraints(spec)
    for op, version in constraints:
        if op == "!=*":
            if len(version) == 2:
                facts.append(["python_version", "!=", "'%s.%s'" % (version[0], version[1])])
            elif len(version) == 3:
                facts.append(["python_full_version", "!=", "'%s.%s.%s'" % (version[0], version[1], version[2])])
            continue
        if op in ["~=", "==*"]:
            prefix = version[:-1] if op == "~=" else version
            upper = prefix[:-1] + [prefix[-1] + 1]
            facts.append(["python_full_version", "<", "'" + ".".join([str(n) for n in upper]) + "'"])
            op = ">="
        facts.append(["python_full_version", op, "'" + ".".join([str(n) for n in version]) + "'"])
    floor = _pypi_floor(facts)
    if floor == None or not _pypi_matches(floor, constraints):
        _pyproject_error("requires-python " + spec + " has no supported interpreter (Python 3.11 or later).")
    return facts

def _pyproject_testenv(text):
    section = ""
    field = ""
    deps = []
    unittest = []
    for raw in text.splitlines():
        line = raw.partition("#")[0].strip()
        if not line:
            continue
        if line.startswith("["):
            section = line
            field = ""
            continue
        if section != "[testenv]":
            continue
        if raw == raw.lstrip():
            key, _, value = line.partition("=")
            field = key.strip()
            line = value.strip()
        if field == "deps" and line and not line.startswith("-") and ":" not in line and "{" not in line:
            deps.append(line)
        if field == "commands" and line.split()[:3] in [[exe, "-m", "unittest"] for exe in ["{envpython}", "python", "python3"]]:
            unittest.append(line)
    return deps, unittest

def _pyproject_tests(ctx, document, roots, unittest):
    pytest_roots = [root for root in roots if root[0] == "pytest"]
    if pytest_roots and all([root[2] for root in pytest_roots]):
        facts = _python_facts(_python_executable(ctx, managed = True))
        pytest_roots = [root for root in pytest_roots if _pypi_marker(" and ".join(root[2]), None, facts) == ""]
    if not pytest_roots and not unittest:
        return []
    for target in declared_targets(ctx["label"]["package"]):
        if target["name"] == "tests" or target["kind"] == "pytest_test":
            return []
    owner = "./" + ctx["label"]["name"]
    return [{"kind": "pytest_test", "name": "tests", "srcs": ["**/*.py"],
             "attrs": {"packages": owner, "data": ["**/*"], "_pyproject": True,
                       "_build_project": bool(document.get("build-system", {}).get("build-backend")),
                       "_unittest": unittest, "_mixed": bool(unittest and pytest_roots)},
             "dependencies": {"packages": [owner]}}]

pyproject = native_project(
    target_kind = "python_dependencies",
    docs = "Recognizes Python dependencies and pytest suites from pyproject.toml.",
    markers = ["pyproject.toml"],
    target_name = "python",
    manifests = ["pyproject.toml", "uv.lock", "tox.ini", ".gitmodules"] + _PYPROJECT_TEST_FILES,
    exclude = _native_project_generated_dirs() + [".venv", "venv", ".tox"],
    on_match = "stop",
)
