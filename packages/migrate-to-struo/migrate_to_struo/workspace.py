"""Migrates a Bazel workspace to `struo.star` packages."""

import os
import re
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path

from . import emit
from .labels import FLAG_RULES, LabelError, constraint_token, flag_token, setting_token, split_label, to_visibility
from .rules import RULES_CC, RULES_RUST, Converter, Finding, Folded, NotMigrated
from .starlark import read_build_file, read_module_file

BUILD_NAMES = ("BUILD.bazel", "BUILD")
SKYLIB = "@bazel_skylib//"
# Root declarations in the order the root struo.star lists them.
ROOT_ORDER = FLAG_RULES + ("config_setting", "platform")
SUPPORTED = {"rust_library", "rust_binary", "rust_test", "cc_library", "genrule", "filegroup", "alias", "test_suite"}
# Calls Bazel evaluates for the package rather than declaring a target.
PACKAGE_CALLS = {"package", "licenses", "exports_files", "package_group"}


@dataclass
class Package:
    path: str  # workspace-relative, "" for the root
    build_file: str
    source: str
    targets: list = field(default_factory=list)  # (name, Target)
    commented: list = field(default_factory=list)  # emitted comment blocks


@dataclass
class Migration:
    workspace: Path
    packages: list
    findings: list
    root: list = field(default_factory=list)  # flag, config_setting and platform calls

    def render(self, package):
        header = (
            f"# Migrated from {package.build_file} by migrate-to-struo.\n"
            "# The Bazel file is unchanged; review the findings in MIGRATION.md.\n\n"
        )
        blocks = []
        if not package.path:
            blocks.append(
                "# Workspace root. Keeps Bazel's MODULE.bazel, which stays next to this\n"
                "# file, from also loading as a native Bazel project.\n"
                'workspace(exclude = ["MODULE.bazel"])\n'
            )
            blocks += sorted(self.root, key=lambda block: ROOT_ORDER.index(block.split("(", 1)[0]))
        blocks += [emit.call(t.kind, {"name": name, **t.kwargs}) for name, t in package.targets]
        blocks += package.commented
        return header + "\n".join(blocks)


def discover(workspace):
    found = []
    for root, dirs, files in os.walk(workspace):
        dirs[:] = sorted(
            d for d in dirs if not d.startswith(".") and not d.startswith("bazel-") and not os.path.islink(os.path.join(root, d))
        )
        for name in BUILD_NAMES:
            if name in files:
                rel = Path(root).relative_to(workspace).as_posix()
                found.append(("" if rel == "." else rel, name))
                break
    return found


def module_defaults(workspace):
    defaults = {"edition": None, "unsupported": []}
    module = workspace / "MODULE.bazel"
    if not module.exists():
        return defaults
    for name, kwargs, line in read_module_file(module.read_text()):
        if name.endswith(".toolchain") and "edition" in kwargs:
            defaults["edition"] = kwargs["edition"]
        if name == "bazel_dep" and kwargs.get("name") not in ("rules_rust", "rules_cc", "platforms", "bazel_skylib", None):
            defaults["unsupported"].append((line, f"`bazel_dep({kwargs['name']})` has no Struo equivalent; targets that load from it are not migrated."))
        if name in ("git_override", "archive_override", "single_version_override", "local_path_override"):
            defaults["unsupported"].append((line, f"`{name}` is not migrated; Struo resolves rules_rust and rules_cc behavior with its own kinds."))
        if name.endswith(".from_cargo") or name.startswith("crate."):
            defaults["unsupported"].append((line, "Third-party crates from crate_universe are not migrated; declare a cargo_workspace target."))
    return defaults


def rule_of(call, build):
    """Returns the rules_rust/rules_cc rule a call names, or why it cannot."""
    if call.function in build.loads:
        label, symbol = build.loads[call.function]
        if label.startswith(RULES_RUST) or label.startswith(RULES_CC):
            return symbol, None
        if label.startswith(SKYLIB) and symbol in FLAG_RULES:
            return symbol, None
        return None, f"`{call.function}` is a macro or rule from `{label}`; port it to a Struo Starlark module and `load()` it."
    if call.function in ("cc_library", "genrule", "filegroup", "alias", "test_suite"):
        return call.function, None
    return None, f"`{call.function}` has no Struo target kind yet."


def config_setting_finding(build_file, call, package, tokens, calls, root):
    name = call.kwargs.get("name", "")
    location = f"{build_file}:{call.line}"
    try:
        token, flags, match_all = setting_token(name, call.kwargs, package, calls)
    except LabelError as error:
        return Finding("unsupported", location, name, f"{error}; selects on it are left out.")
    label = f"//{package}:{name}"
    if tokens.setdefault(token, label) != label:
        return Finding("unsupported", location, name, f"`{label}` and `{tokens[token]}` both become select token `{token}`; rename one in the migrated files.")
    if match_all is not None:
        root.append(emit.call("config_setting", {"name": token, "match_all": match_all}))
        return None
    if flags is None:
        return Finding("changed", location, name, f"config_setting became the built-in select token `{token}`, which Struo sets from the target platform.")
    bazel = " ".join(flags) or "its flags"
    return Finding(
        "changed",
        location,
        name,
        f"config_setting became select token `{token}`. Where Bazel ran with `{bazel}` (directly or through a .bazelrc --config), "
        f"run Struo with `--config token={token}`, or add it to `workspace(configuration = {{\"tokens\": [...]}})` to make it the default.",
    )


def flag_declaration(rule, build_file, call, flags, root):
    """A skylib flag becomes the Struo flag of the same name in the root."""
    name = call.kwargs.get("name", "")
    location = f"{build_file}:{call.line}"
    if name in flags:
        return Finding("unsupported", location, name, f"Another flag is also named `{name}`; Struo flag names are global, so rename one.")
    flags[name] = location
    kwargs = {"name": name, "build_setting_default": call.kwargs.get("build_setting_default")}
    if rule == "string_flag" and call.kwargs.get("values"):
        kwargs["values"] = call.kwargs["values"]
    root.append(emit.call(rule, kwargs))
    dropped = sorted(set(call.kwargs) - {"name", "build_setting_default", "values", "visibility"})
    if dropped:
        return Finding("dropped", location, name, f"Flag arguments {dropped} have no Struo equivalent and were dropped.")
    return None


def platform_names(calls):
    keys = [key for key, (_, call) in calls.items() if call.function == "platform"]
    counts = Counter(name for _, name in keys)
    reserved = set(counts)
    names = {}
    for package, name in sorted(keys):
        candidate = name
        if package and counts[name] > 1:
            candidate = f"{package}.{name}"
        if candidate != name or not re.fullmatch(r"[a-zA-Z0-9_.-]+", name):
            candidate = re.sub(r"[^a-zA-Z0-9_.-]", ".", candidate) or "platform"
            while candidate in reserved:
                candidate += "_"
            reserved.add(candidate)
        names[package, name] = candidate
    return names


def platform_constraints(call, package, calls):
    """Validate the whole chain but emit only this platform's own settings."""
    seen, constraints = set(), {}
    while True:
        key = (package, call.kwargs.get("name"))
        if key in seen:
            raise LabelError(f"cycle in platform parents at `//{package}:{key[1]}`")
        seen.add(key)
        unsupported = sorted(set(call.kwargs) - {"name", "parents", "constraint_values", "visibility", "tags"})
        if unsupported:
            raise LabelError(f"unsupported platform attributes: {', '.join(unsupported)}")
        local = set()
        values = call.kwargs.get("constraint_values", [])
        parents = call.kwargs.get("parents", [])
        if not isinstance(values, list) or not isinstance(parents, list) or not all(isinstance(item, str) for item in values + parents):
            raise LabelError("platform constraints and parents must be literal lists of labels")
        for label in values:
            token = constraint_token(label, package, calls)
            if label.startswith("@platforms//os:"):
                setting = "os"
            elif label.startswith("@platforms//cpu:"):
                setting = "arch"
            else:
                value = split_label(label, package)
                owner = calls[value][1].kwargs.get("constraint_setting")
                if not isinstance(owner, str) or not owner:
                    raise LabelError(f"`{label}` has no constraint setting")
                owner_package, owner_name = split_label(owner, value[0])
                setting = f"//{owner_package}:{owner_name}"
            if setting in local:
                raise LabelError(f"multiple values for the constraint setting of `{label}`")
            local.add(setting)
            if len(seen) == 1:
                constraints[setting] = token
        if not parents:
            return constraints
        if len(parents) != 1:
            raise LabelError("expected one platform parent")
        parent = split_label(parents[0], package)
        found = calls.get(parent)
        if not found or found[1].function != "platform":
            raise LabelError(f"`{parents[0]}` is not a platform in this workspace")
        package, call = parent[0], found[1]


def platform_declaration(build_file, call, package, calls, names, root):
    name = call.kwargs.get("name", "")
    location = f"{build_file}:{call.line}"
    if not name:
        return Finding("unsupported", location, name, "platform not migrated: expected a name.")
    try:
        constraints = platform_constraints(call, package, calls)
    except LabelError as error:
        return Finding("unsupported", location, name, f"platform not migrated: {error}.")
    kwargs = {"name": names[package, name]}
    if parents := call.kwargs.get("parents"):
        kwargs["parents"] = [names[split_label(parents[0], package)]]
    for key in ("os", "arch"):
        if key in constraints:
            kwargs[key] = constraints.pop(key)
    if constraints:
        kwargs["constraints"] = constraints
    root.append(emit.call("platform", kwargs))
    return Finding("changed", location, name, f"Where Bazel ran with `--platforms=//{package}:{name}`, run Struo with `--config platform={kwargs['name']}`.")


def bazelrc_findings(workspace, calls, platforms):
    """Maps each `.bazelrc` line to the select tokens its flags turn on.
    Lines whose flags match no config_setting are reported as not migrated."""
    rc = workspace / ".bazelrc"
    if not rc.exists():
        return []
    settings = {}
    for (package, name), (_, call) in calls.items():
        if call.function == "config_setting":
            try:
                token, flags, _ = setting_token(name, call.kwargs, package, calls)
            except LabelError:
                continue
            if flags:
                settings.setdefault(token, set(flags))
    findings = []
    for number, line in enumerate(rc.read_text().splitlines(), 1):
        words = line.split("#", 1)[0].split()
        if not words:
            continue
        command, _, config = words[0].partition(":")
        flags = set(words[1:])
        tokens = sorted(token for token, needed in settings.items() if needed <= flags)
        covered = set().union(*(settings[t] for t in tokens)) if tokens else set()
        struo = [f"--config token={t}" for t in tokens]
        for word in sorted(flags - covered):
            mapped = _struo_config(word, calls, platforms)
            if mapped:
                struo.append(mapped)
                covered.add(word)
        location = f".bazelrc:{number}"
        if struo:
            run = f"`bazel {command} --config={config}`" if config else f"every `bazel {command}`"
            findings.append(Finding("changed", location, "", f"Where Bazel ran {run}, run Struo with `{' '.join(struo)}`."))
        if flags - covered:
            findings.append(Finding("unsupported", location, "", f"Bazel flags {sorted(flags - covered)} are not migrated; Struo has no equivalent."))
    return findings


def _struo_config(word, calls, platforms):
    """The Struo `--config` for a Bazel flag that sets a skylib flag or
    chooses a platform declared in this workspace, else `None`."""
    name, _, value = word.partition("=")
    if name == "--platforms":
        try:
            key = split_label(value, "")
        except LabelError:
            return None
        return f"--config platform={platforms[key]}" if key in platforms else None
    if name.startswith("--//") or name.startswith("--@//"):
        if not value:
            value = "true"
        token = flag_token(name[2:], value, "", calls)
        return f"--config {token}" if token else None
    return None


def migrate(workspace):
    workspace = Path(workspace).resolve()
    defaults = module_defaults(workspace)
    findings = [Finding("unsupported", f"MODULE.bazel:{line}", "", message) for line, message in defaults["unsupported"]]
    for name in ("WORKSPACE", "WORKSPACE.bazel"):
        if (workspace / name).exists():
            findings.append(Finding("unsupported", name, "", f"`{name}` is not migrated; Struo reads none of its settings."))

    parsed = []
    calls = {}
    for path, build_name in discover(workspace):
        build_file = f"{path}/{build_name}" if path else build_name
        build = read_build_file((workspace / build_file).read_text())
        parsed.append((path, build_file, build))
        for call in build.calls:
            if "name" in call.kwargs:
                rule, _ = rule_of(call, build)
                calls[(path, call.kwargs["name"])] = (rule, call)

    groups = {key: call.kwargs for key, (_, call) in calls.items() if call.function == "package_group"}
    platforms = platform_names(calls)
    packages = []
    tokens = {}  # select token -> config_setting label, to catch two settings sharing a name
    flags = {}  # flag name -> where it was declared
    root = []  # root-only declarations: flags, config settings and platforms
    for path, build_file, build in parsed:
        package = Package(path, build_file, "")
        pkg_defaults = {"edition": defaults["edition"], "visibility": ["private"]}
        converter = Converter(workspace, path, build_file, calls, pkg_defaults, findings)
        for statement in build.skipped:
            findings.append(Finding("unsupported", f"{build_file}:{statement.line}", "", f"Statement not migrated: it {statement.reason}."))
            package.commented.append(emit.commented(statement.source, statement.reason))
        for call in build.calls:
            if call.function in PACKAGE_CALLS:
                if call.function == "package" and "default_visibility" in call.kwargs:
                    try:
                        pkg_defaults["visibility"] = to_visibility(call.kwargs["default_visibility"], path, groups)
                    except LabelError as error:
                        findings.append(Finding("unsupported", f"{build_file}:{call.line}", "", f"default_visibility not migrated: {error}."))
                elif call.function == "package_group":
                    pass  # Expanded into the visibility of each target that names it.
                else:
                    findings.append(Finding("dropped", f"{build_file}:{call.line}", "", f"`{call.function}()` has no Struo equivalent and was dropped."))
                continue
            name = call.kwargs.get("name", "")
            rule, reason = rule_of(call, build)
            finding = None
            if call.function == "config_setting":
                finding = config_setting_finding(build_file, call, path, tokens, calls, root)
            elif rule in FLAG_RULES:
                finding = flag_declaration(rule, build_file, call, flags, root)
            elif call.function == "platform":
                finding = platform_declaration(build_file, call, path, calls, platforms, root)
                if finding.severity == "unsupported":
                    platforms.pop((path, name), None)
            elif call.function in ("constraint_setting", "constraint_value"):
                if call.function == "constraint_value":
                    finding = Finding("changed", f"{build_file}:{call.line}", name, f"constraint_value became the token `{name}`, which platforms and `target_compatible_with` name.")
            else:
                finding = False
            if finding is not False:
                if finding:
                    findings.append(finding)
                continue
            try:
                if rule is None:
                    raise NotMigrated(reason)
                if "visibility" in call.kwargs:
                    try:
                        call.kwargs["visibility"] = to_visibility(call.kwargs["visibility"], path, groups)
                    except LabelError as error:
                        call.kwargs.pop("visibility")
                        findings.append(Finding("unsupported", f"{build_file}:{call.line}", name, f"visibility not migrated, target is public: {error}."))
                        call.kwargs["visibility"] = None
                package.targets.append((name, converter.convert(call, rule)))
            except Folded as folded:
                findings.append(Finding("changed", f"{build_file}:{call.line}", name, str(folded)))
                package.commented.append(emit.commented(call.source, str(folded), "folded"))
            except NotMigrated as error:
                findings.append(Finding("unsupported", f"{build_file}:{call.line}", name, f"Target not migrated: {error}"))
                package.commented.append(emit.commented(call.source, str(error)))
        packages.append(package)

    migrated = {
        (f"{p.path}/{name}" if p.path else name)
        for p in packages
        for name, _ in p.targets
    }
    for package in packages:
        for name, target in package.targets:
            for attribute, ref in target.refs:
                resolved = f"{package.path}/{ref[2:]}" if ref.startswith("./") and package.path else ref.lstrip("./")
                if resolved not in migrated:
                    findings.append(
                        Finding("unsupported", package.build_file, name, f"`{attribute}` names `{resolved}`, which was not migrated, so this target will not build.")
                    )
    findings += bazelrc_findings(workspace, calls, platforms)
    if root and not any(not p.path for p in packages):
        packages.insert(0, Package("", "MODULE.bazel", ""))
    return Migration(workspace, packages, findings, root)
