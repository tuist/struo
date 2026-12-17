"""Maps Bazel rule calls onto Struo target kinds.

Every Bazel attribute is either translated, or reported. A converter that
meets an attribute it does not know leaves it in `call.kwargs`, and the
caller reports it as not migrated.
"""

import re
from dataclasses import dataclass, field
from pathlib import Path

from .labels import PLATFORM_CONDITIONS, LabelError, constraint_token, setting_token, split_label, to_target_ref
from .starlark import Concat, Glob, Select, has_select

RULES_RUST = "@rules_rust//"
RULES_CC = "@rules_cc//"

# Bazel test sizes and timeouts, in seconds.
TEST_TIMEOUTS = {"short": 60, "moderate": 300, "long": 900, "eternal": 3600}
SIZE_TIMEOUTS = {"small": "short", "medium": "moderate", "large": "long", "enormous": "eternal"}
SIZES = set(SIZE_TIMEOUTS)
# Tags that change how Bazel schedules a test. Struo keeps them only as labels.
BEHAVIOR_TAGS = {"manual", "exclusive", "local", "no-sandbox", "no-cache", "no-remote", "requires-network", "external", "flaky"}

C_SOURCES = (".c", ".cc", ".cpp", ".cxx", ".C")
C_HEADERS = (".h", ".hh", ".hpp", ".hxx", ".inc", ".ipp")


class NotMigrated(Exception):
    """The whole target is left out; its source is kept as a comment."""


class Folded(Exception):
    """The target became part of the targets that use it; its source is kept
    as a comment."""


# The `cargo_build_script` attributes a Rust target's `build_script` and
# `build_deps` carry over.
BUILD_SCRIPT_ATTRS = {"name", "srcs", "deps", "edition", "visibility"}


@dataclass
class Finding:
    severity: str  # "unsupported", "changed" or "dropped"
    location: str
    target: str
    message: str


@dataclass
class Target:
    kind: str
    kwargs: dict
    refs: list = field(default_factory=list)  # (attribute, ref) pairs to check


class Converter:
    """Converts the calls of one package. `targets` holds the Bazel calls of
    every package, keyed by `(package, name)`, for `crate` inheritance."""

    def __init__(self, workspace, package, build_path, targets, defaults, findings):
        self.workspace = Path(workspace)
        self.package = package
        self.build_path = build_path
        self.targets = targets
        self.defaults = defaults
        self.findings = findings

    def note(self, severity, call, message):
        name = call.kwargs.get("name", "")
        self.findings.append(Finding(severity, f"{self.build_path}:{call.line}", name, message))

    def convert(self, call, rule):
        handler = {
            "rust_library": self.rust_library,
            "rust_binary": self.rust_binary,
            "rust_test": self.rust_test,
            "cc_library": self.cc_library,
            "genrule": self.genrule,
            "filegroup": self.filegroup,
            "alias": self.alias,
            "test_suite": self.test_suite,
        }.get(rule)
        if handler is None:
            if rule == "cargo_build_script":
                self.build_script_source(call)
                raise Folded("Became `build_script` and `build_deps` on the Rust targets that depend on it.")
            raise NotMigrated(f"`{rule}` has no Struo target kind yet.")
        if "/" in call.kwargs.get("name", ""):
            raise NotMigrated("Struo target names cannot contain `/`.")
        if "srcs" in call.unevaluated:
            raise NotMigrated(f"`srcs` {call.unevaluated['srcs']}.")
        kwargs = dict(call.kwargs)
        target = handler(call, kwargs)
        self.common(call, kwargs, target)
        for key in kwargs:
            self.note("unsupported", call, f"Attribute `{key}` is not migrated; Struo has no equivalent for `{rule}`.")
        for key, reason in call.unevaluated.items():
            self.note("unsupported", call, f"Attribute `{key}` was left out because it {reason}.")
        return target

    # Attributes every rule accepts.

    def common(self, call, kwargs, target):
        kwargs.pop("name", None)
        visibility = kwargs.pop("visibility", None)
        if "visibility" not in call.kwargs:
            visibility = self.defaults["visibility"]
        if visibility:
            target.kwargs["visibility"] = visibility
        for key in ("testonly", "deprecation", "licenses", "features", "exec_compatible_with"):
            if key in kwargs:
                del kwargs[key]
                self.note("dropped", call, f"`{key}` has no Struo equivalent and was dropped.")
        if "tags" in kwargs:
            tags = kwargs.pop("tags")
            if target.kind == "rust_test":
                target.kwargs["labels"] = tags + [label for label in target.kwargs.get("labels", []) if label not in tags]
            else:
                self.note("dropped", call, f"Tags {tags} were dropped; only test targets keep tags, as labels.")
            behavior = sorted(BEHAVIOR_TAGS.intersection(tags))
            if behavior:
                exception = ", except that a test_suite without `tests` skips `manual` tests" if "manual" in behavior else ""
                self.note("changed", call, f"Struo does not act on Bazel tags {behavior}{exception}; they are kept as labels.")
        if "target_compatible_with" in kwargs:
            value = kwargs.pop("target_compatible_with")
            convert = lambda labels: [constraint_token(label, self.package, self.targets) for label in labels]
            try:
                target.kwargs["target_compatible_with"] = self.select_keys(call, "target_compatible_with", value, convert)
            except LabelError as error:
                self.note("changed", call, f"`target_compatible_with` was dropped, so Struo builds this target on every platform: {error}.")

    def ref(self, call, attribute, label):
        try:
            return to_target_ref(label, self.package)
        except LabelError as error:
            self.note("unsupported", call, f"`{attribute}` entry dropped: {error}.")
            return None

    def condition(self, label):
        if label in PLATFORM_CONDITIONS:
            return PLATFORM_CONDITIONS[label]
        key = split_label(label, self.package)
        setting = self.targets.get(key)
        if setting is None or setting[1].function != "config_setting":
            raise LabelError(f"select() condition `{label}` is not a config_setting in this workspace")
        return setting_token(key[1], setting[1].kwargs, key[0], self.targets)[0]

    def select_keys(self, call, attribute, value, convert=lambda v: v):
        """Rewrites select() conditions as Struo tokens; plain values pass through."""
        if isinstance(value, Concat):
            return Concat(tuple(self.select_keys(call, attribute, part, convert) for part in value.parts))
        if not isinstance(value, Select):
            return convert(value)
        branches = {}
        for condition, branch in value.branches:
            try:
                token = self.condition(condition)
            except LabelError as error:
                self.note("unsupported", call, f"`{attribute}` branch dropped: {error}.")
                continue
            branches[token] = convert(branch)
        return Select(tuple(branches.items()))

    def refs(self, call, target, attribute, labels):
        if isinstance(labels, (Select, Concat)):
            return self.select_keys(call, attribute, labels, lambda v: self.refs(call, target, attribute, v))
        out = []
        for label in labels:
            ref = self.ref(call, attribute, label)
            if ref:
                out.append(ref)
                target.refs.append((attribute, ref))
        return out

    def files(self, call, attribute, value, target=None):
        """Package-relative file paths or globs. An entry that names a target
        becomes a target reference when `target` can take one in `attribute`;
        otherwise the whole target is not migrated."""
        if has_select(value):
            return self.select_keys(call, attribute, value, lambda v: self.files(call, attribute, v, target))
        if isinstance(value, Glob):
            return value
        out = []
        for entry in value:
            key = self.named_target(entry)
            if key is None:
                if entry.startswith("//") or entry.startswith("@"):
                    raise NotMigrated(f"`{attribute}` names `{entry}`, which is not a target in this workspace; Struo sources are files of the package.")
                out.append(entry.lstrip(":"))
                continue
            if target is None:
                raise NotMigrated(
                    f"`{attribute}` uses the files of target `{entry}`; Struo's `{call.function}` reads its "
                    "sources while the graph loads and cannot take files another target generates."
                )
            ref = to_target_ref(f"//{key[0]}:{key[1]}", self.package)
            target.refs.append((attribute, ref))
            out.append(ref)
        return out

    def source_tree_files(self, target, entry):
        """The package-relative paths `entry` stands for in the source tree:
        the entry itself for a file, and a genrule's `outs` for a reference
        to a genrule of this package, as Struo stages a crate's sources."""
        if ("srcs", entry) not in target.refs:
            return [entry]
        for (package, name), (_, call) in self.targets.items():
            if package == self.package and call.function == "genrule" and to_target_ref(f"//{package}:{name}", self.package) == entry:
                return list(call.kwargs.get("outs") or [])
        return []

    def named_target(self, entry):
        """The `(package, name)` of the target a source entry names, or `None`
        for a file. A genrule output names the genrule that writes it."""
        if entry.startswith("@") and not entry.startswith("@//") and not entry.startswith("@@//"):
            return None
        if not (entry.startswith(":") or entry.startswith("//") or entry.startswith("@")) and "/" in entry:
            return None
        try:
            key = split_label(entry, self.package)
        except LabelError:
            return None
        if key in self.targets:
            return key
        for (package, name), (_, call) in self.targets.items():
            if package == key[0] and call.function == "genrule" and key[1] in (call.kwargs.get("outs") or []):
                if len(call.kwargs["outs"]) != 1:
                    raise NotMigrated(
                        f"`{entry}` is one output of genrule `{name}`, which writes several; Struo passes all of a target's files."
                    )
                return (package, name)
        return None

    def expand(self, value):
        """The files `value` names; for a select, those of every branch."""
        if isinstance(value, (Select, Concat)):
            return sorted({f for part in _alternatives(value) for f in self.expand(part)})
        if isinstance(value, list):
            return list(value)
        root = self.workspace / self.package
        found = set()
        for pattern in value.include:
            found.update(p.relative_to(root).as_posix() for p in root.glob(pattern) if p.is_file())
        for pattern in value.exclude:
            found.difference_update(p.relative_to(root).as_posix() for p in root.glob(pattern))
        return sorted(found)

    # Rust.

    def rust(self, call, kwargs, kind, crate_type, default_root, inherited=None):
        target = Target(kind, {})
        base = dict(inherited or {})
        srcs = kwargs.pop("srcs", None)
        if srcs is None:
            srcs = base.get("srcs", [])
        srcs = self.files(call, "srcs", srcs, target)
        target.kwargs["srcs"] = srcs

        crate_name = kwargs.pop("crate_name", None)
        root = kwargs.pop("crate_root", None) or base.get("crate_root")
        if root is None:
            files = [path for entry in self.expand(srcs) for path in self.source_tree_files(target, entry)]
            name = crate_name or call.kwargs["name"].replace("-", "_")
            root = (files[0] if len(files) == 1 else None) or _shortest(files, default_root) or _shortest(files, name + ".rs")
            if root is None:
                raise NotMigrated(f"No crate root: srcs has no `{default_root}` or `{name}.rs`; set `crate_root`.")
        if crate_name:
            target.kwargs["crate_name"] = crate_name
        if root != ("src/main.rs" if crate_type == "bin" and kind == "rust_binary" else "src/lib.rs"):
            target.kwargs["crate_root"] = root
        edition = kwargs.pop("edition", None) or base.get("edition") or self.defaults["edition"]
        if edition and edition != "2021":
            target.kwargs["edition"] = edition

        deps = self.fold_build_script(call, target, _add(base.get("deps", []), kwargs.pop("deps", [])))
        deps = _add(deps, _add(base.get("link_deps", []), kwargs.pop("link_deps", [])))
        if deps:
            target.kwargs["deps"] = self.refs(call, target, "deps", deps)
        proc_macros = _add(base.get("proc_macro_deps", []), kwargs.pop("proc_macro_deps", []))
        if proc_macros:
            target.kwargs.setdefault("dependencies", {})["proc_macro_deps"] = self.refs(call, target, "proc_macro_deps", proc_macros)
        for key in ("crate_features", "rustc_flags", "rustc_env", "data", "compile_data"):
            value = kwargs.pop(key, None) or base.get(key)
            if not value:
                continue
            if key in ("crate_features", "rustc_flags"):
                target.kwargs[key] = self.select_keys(call, key, value)
            elif has_select(value):
                self.note("unsupported", call, f"`{key}` uses select(), which Struo accepts only on configurable attributes; it was left out.")
            else:
                target.kwargs[key] = self.files(call, key, value) if key in ("data", "compile_data") else value
        return target

    def build_script_source(self, call):
        """The script file of a `cargo_build_script` a Rust target's
        `build_script` can take over."""
        extra = sorted(set(call.kwargs) - BUILD_SCRIPT_ATTRS)
        if extra:
            raise NotMigrated(f"`cargo_build_script` sets {', '.join(f'`{key}`' for key in extra)}, which Struo's `build_script` does not take.")
        srcs = call.kwargs.get("srcs")
        if not isinstance(srcs, list) or len(srcs) != 1 or not isinstance(srcs[0], str) or srcs[0].startswith((":", "//", "@")):
            raise NotMigrated("`cargo_build_script` must list one script file in `srcs` to become a `build_script`.")
        return srcs[0]

    def fold_build_script(self, call, target, deps):
        """`deps` without the `cargo_build_script` of this package it names,
        which becomes the target's `build_script` and `build_deps`."""
        if not isinstance(deps, list):
            return deps
        kept, scripts = [], []
        for dep in deps:
            try:
                key = split_label(dep, self.package) if isinstance(dep, str) else None
            except LabelError:
                key = None
            found = self.targets.get(key) if key else None
            if found and found[0] == "cargo_build_script":
                scripts.append((key, found[1]))
            else:
                kept.append(dep)
        if not scripts:
            return deps
        if len(scripts) > 1:
            raise NotMigrated("`deps` names more than one `cargo_build_script`; a Struo Rust target has one `build_script`.")
        (package, name), script = scripts[0]
        if package != self.package:
            raise NotMigrated(f"`deps` names `cargo_build_script` `//{package}:{name}` from another package; move it next to this target.")
        target.kwargs["build_script"] = self.build_script_source(script)
        build_deps = script.kwargs.get("deps") or []
        if build_deps:
            target.kwargs.setdefault("dependencies", {})["build_deps"] = self.refs(script, target, "build_deps", build_deps)
        return kept

    def rust_library(self, call, kwargs):
        return self.rust(call, kwargs, "rust_library", "lib", "lib.rs")

    def rust_binary(self, call, kwargs):
        target = self.rust(call, kwargs, "rust_binary", "bin", "main.rs")
        if "env" in kwargs:
            target.kwargs["run_env"] = kwargs.pop("env")
        if "args" in kwargs:
            target.kwargs["args"] = kwargs.pop("args")
        return target

    def rust_test(self, call, kwargs):
        inherited = None
        crate_type, default_root = "bin", "main.rs"
        if "crate" in kwargs:
            label = kwargs.pop("crate")
            try:
                key = split_label(label, self.package)
            except LabelError as error:
                raise NotMigrated(f"`crate`: {error}.")
            crate = self.targets.get(key)
            if crate is None:
                raise NotMigrated(f"`crate = \"{label}\"` names a target that was not migrated as a rust_library or rust_binary, such as one a macro declares.")
            if crate[0] not in ("rust_library", "rust_binary"):
                raise NotMigrated(f"`crate = \"{label}\"` must name a rust_library or rust_binary.")
            rule, crate_call = crate
            if rule == "rust_library" and "crate_root" not in kwargs:
                target = self.rust_test_of_library(call, kwargs, label)
                return self.test_settings(call, kwargs, target)
            if key[0] != self.package:
                raise NotMigrated(f"`crate = \"{label}\"` is in another package; move the test next to its crate.")
            inherited = dict(crate_call.kwargs)
            crate_type, default_root = ("lib", "lib.rs") if rule == "rust_library" else ("bin", "main.rs")
            self.note(
                "changed",
                call,
                f"`crate = \"{label}\"` became a test crate that compiles `{label}`'s sources and deps itself; "
                "Struo's `crate` takes only a rust_library and no `crate_root`.",
            )
        target = self.rust(call, kwargs, "rust_test", crate_type, default_root, inherited)
        return self.test_settings(call, kwargs, target)

    def rust_test_of_library(self, call, kwargs, label):
        """`crate` on a library: Struo compiles the library's crate as the test."""
        target = Target("rust_test", {})
        refs = self.refs(call, target, "crate", [label])
        if not refs:
            raise NotMigrated(f"`crate = \"{label}\"` names a target that was not migrated.")
        target.kwargs["crate"] = refs[0]
        srcs = kwargs.pop("srcs", [])
        if srcs:
            target.kwargs["srcs"] = self.files(call, "srcs", srcs, target)
        for key in ("crate_name", "edition"):
            if key in kwargs:
                target.kwargs[key] = kwargs.pop(key)
        deps = _add(kwargs.pop("deps", []), kwargs.pop("link_deps", []))
        if deps:
            target.kwargs["deps"] = self.refs(call, target, "deps", deps)
        proc_macros = kwargs.pop("proc_macro_deps", [])
        if proc_macros:
            target.kwargs.setdefault("dependencies", {})["proc_macro_deps"] = self.refs(call, target, "proc_macro_deps", proc_macros)
        for key in ("crate_features", "rustc_flags"):
            if kwargs.get(key):
                target.kwargs[key] = self.select_keys(call, key, kwargs.pop(key))
        for key in ("rustc_env", "data", "compile_data"):
            value = kwargs.pop(key, None)
            if not value:
                continue
            if has_select(value):
                self.note("unsupported", call, f"`{key}` uses select(), which Struo accepts only on configurable attributes; it was left out.")
            else:
                target.kwargs[key] = self.files(call, key, value) if key in ("data", "compile_data") else value
        return target

    def test_settings(self, call, kwargs, target):
        size = kwargs.pop("size", None) or "medium"
        timeout = kwargs.pop("timeout", None) or SIZE_TIMEOUTS[size]
        target.kwargs["timeout_ms"] = TEST_TIMEOUTS[timeout] * 1000
        if self.suites_filter_by_size():
            # Bazel counts a test's size as a tag when a test_suite filters by
            # tags; Struo suites match labels.
            target.kwargs["labels"] = [size]
        if "env" in kwargs:
            target.kwargs["test_env"] = kwargs.pop("env")
        if "args" in kwargs:
            target.kwargs["args"] = kwargs.pop("args")
        for key in ("flaky", "shard_count", "local"):
            if key in kwargs:
                kwargs.pop(key)
                self.note("dropped", call, f"Struo does not support `{key}` on tests; it was dropped.")
        return target

    # C and C++.

    def c_files(self, call, target, srcs, hdrs):
        """Keeps Bazel's private headers in `srcs`, where c_library keeps them private."""
        # `header_globs` takes patterns only; a glob with excludes expands to
        # files, so it goes into `hdrs` instead.
        headers, header_globs = [], []

        def add_headers(value):
            if isinstance(value, Glob) and not value.exclude:
                header_globs.extend(value.include)
            else:
                headers.append(value) if isinstance(value, Glob) else headers.extend(value)

        add_headers(hdrs)
        if not isinstance(srcs, Glob):
            generated = [ref for _, ref in target.refs]
            other = [s for s in srcs if not s.endswith(C_SOURCES + C_HEADERS) and s not in generated]
            if other:
                raise NotMigrated(f"`srcs` has files c_library cannot compile: {other}.")
        target.kwargs["srcs"] = srcs
        if headers:
            target.kwargs["hdrs"] = _sum(headers)
        if header_globs:
            target.kwargs["header_globs"] = header_globs

    def c_selected_files(self, call, target, srcs, hdrs):
        """Keeps selects on `srcs` and `hdrs` as written."""
        files = [f for part in _alternatives(srcs) for f in (part.include if isinstance(part, Glob) else part)]
        generated = [ref for _, ref in target.refs]
        other = [f for f in files if not f.endswith(C_SOURCES + C_HEADERS) and f not in generated]
        if other:
            raise NotMigrated(f"`srcs` has files c_library cannot compile: {other}.")
        target.kwargs["srcs"] = srcs
        if hdrs:
            target.kwargs["hdrs"] = hdrs

    def cc_library(self, call, kwargs):
        target = Target("c_library", {})
        srcs = self.files(call, "srcs", kwargs.pop("srcs", []), target)
        hdrs = self.files(call, "hdrs", kwargs.pop("hdrs", []))
        if has_select(srcs) or has_select(hdrs):
            self.c_selected_files(call, target, srcs, hdrs)
        else:
            self.c_files(call, target, srcs, hdrs)
        textual = self.files(call, "textual_hdrs", kwargs.pop("textual_hdrs", []))
        if textual:
            target.kwargs["textual_hdrs"] = textual
        for key in ("include_prefix", "strip_include_prefix"):
            if kwargs.get(key):
                target.kwargs[key] = self.select_keys(call, key, kwargs.pop(key))
        options = {
            key: self.select_keys(call, key, kwargs.pop(key, []))
            for key in ("copts", "defines", "includes", "linkopts")
        }
        local_defines = self.select_keys(call, "local_defines", kwargs.pop("local_defines", []), lambda v: [f"-D{d}" for d in v])
        options["copts"] = _plus(options["copts"], local_defines)
        for key, value in options.items():
            if value:
                target.kwargs[key] = value
        deps = kwargs.pop("deps", [])
        if deps:
            target.kwargs["deps"] = self.refs(call, target, "deps", deps)
        return target


    # General rules.

    def genrule(self, call, kwargs):
        target = Target("genrule", {})
        srcs = kwargs.pop("srcs", [])
        if srcs:
            target.kwargs["srcs"] = self.files(call, "srcs", srcs, target)
        outs = kwargs.pop("outs", None)
        if not outs:
            raise NotMigrated("genrule has no `outs`.")
        target.kwargs["outs"] = outs
        tools = _add(kwargs.pop("tools", []), kwargs.pop("exec_tools", []))
        cmd = kwargs.pop("cmd", None)
        bash = kwargs.pop("cmd_bash", None)
        for key in ("cmd_ps", "cmd_bat"):
            if kwargs.pop(key, None) is not None:
                self.note("dropped", call, f"`{key}` was dropped; Struo's genrule runs `cmd` with a POSIX shell.")
        if not cmd and not bash:
            raise NotMigrated("genrule has no `cmd` or `cmd_bash`.")
        executable = kwargs.pop("executable", False)
        if has_select(executable):
            raise NotMigrated("`executable` cannot use select().")
        if executable:
            if len(outs) != 1:
                raise NotMigrated("An executable genrule needs exactly one output.")
            target.kwargs["executable"] = True
        labels = {}
        if tools:
            if has_select(tools):
                raise NotMigrated("`tools` uses select(), and Struo's genrule `tools` is not configurable.")
            target.kwargs["tools"] = self.refs(call, target, "tools", tools)
            labels.update(zip(tools, target.kwargs["tools"]))
        for key, command in (("cmd", cmd), ("cmd_bash", bash)):
            if command is not None:
                target.kwargs[key] = self.select_keys(call, key, command, lambda v: self.genrule_cmd(call, v, labels))
        for key in ("message", "local", "output_to_bindir", "stamp"):
            if key in kwargs:
                kwargs.pop(key)
                self.note("dropped", call, f"genrule `{key}` has no Struo equivalent and was dropped.")
        if tools:
            self.note("changed", call, "genrule `tools` are built for the target configuration, not a separate host configuration.")
        return target

    def genrule_cmd(self, call, cmd, tool_refs):
        """Rewrites the labels inside `$(location ...)` and its relatives."""

        def rewrite(match):
            function, label = match.group(1), match.group(2).strip()
            ref = tool_refs.get(label)
            if ref is None:
                key = self.named_target(label)
                if key is not None:
                    ref = to_target_ref(f"//{key[0]}:{key[1]}", self.package)
                elif label.startswith(":") or label.startswith("//"):
                    pkg, name = split_label(label, self.package)
                    ref = name if pkg == self.package else f"{pkg}/{name}"
                else:
                    ref = label
            return f"$({function} {ref})"

        return LOCATION.sub(rewrite, cmd)

    def filegroup(self, call, kwargs):
        target = Target("filegroup", {})
        target.kwargs["srcs"] = self.files(call, "srcs", kwargs.pop("srcs", []), target)
        if kwargs.pop("data", None):
            self.note("dropped", call, "filegroup `data` was dropped; list runtime files in `srcs`.")
        if "output_group" in kwargs:
            raise NotMigrated("filegroup `output_group` has no Struo equivalent.")
        return target

    def alias(self, call, kwargs):
        actual = kwargs.pop("actual", None)
        if actual is None:
            raise NotMigrated("alias has no `actual`.")
        if has_select(actual):
            raise NotMigrated("`actual` uses select(), and Struo's alias `actual` is not configurable.")
        target = Target("alias", {})
        ref = self.ref(call, "actual", actual)
        if ref is None:
            raise NotMigrated(f"`actual = \"{actual}\"` is not a target in this workspace.")
        target.refs.append(("actual", ref))
        target.kwargs["actual"] = ref
        return target

    def test_suite(self, call, kwargs):
        target = Target("test_suite", {})
        tests = kwargs.pop("tests", None)
        if tests:
            target.kwargs["tests"] = self.refs(call, target, "tests", tests)
        tags = kwargs.pop("tags", None)
        if tags:
            target.kwargs["tags"] = tags
        return target

    def suites_filter_by_size(self):
        """Whether a test_suite in the workspace filters its tests by size."""
        return any(
            rule == "test_suite" and SIZES.intersection(tag.lstrip("+-") for tag in suite.kwargs.get("tags") or [])
            for rule, suite in self.targets.values()
        )


# `$(location x)` and the other functions that take a label.
LOCATION = re.compile(r"\$\((location|locations|execpath|execpaths|rootpath|rootpaths) ([^)]+)\)")


def _sum(items):
    """Plain paths first, then each glob, as `[...] + glob(...)`."""
    paths = [i for i in items if not isinstance(i, Glob)]
    globs = [i for i in items if isinstance(i, Glob)]
    if not globs:
        return paths
    return Concat(tuple(([paths] if paths else []) + globs))


def _alternatives(value):
    """Each list or glob that a value, or any branch of its selects, holds."""
    if isinstance(value, Concat):
        return [alt for part in value.parts for alt in _alternatives(part)]
    if isinstance(value, Select):
        return [alt for _, branch in value.branches for alt in _alternatives(branch)]
    return [value]


def _plus(left, right):
    """`left + right` for lists, globs and selects, as Bazel adds them."""
    if not left or not right:
        return left or right
    if isinstance(left, list) and isinstance(right, list):
        return left + right
    parts = [p for side in (left, right) for p in (side.parts if isinstance(side, Concat) else [side])]
    return Concat(tuple(parts))


def _add(inherited, own):
    """Bazel's `crate` deps plus the test's own, either of which may select()."""
    if has_select(inherited) or has_select(own):
        parts = [p for side in (inherited, own) for p in (side.parts if isinstance(side, Concat) else [side]) if p]
        return parts[0] if len(parts) == 1 else Concat(tuple(parts))
    return list(inherited) + list(own)


def _shortest(files, basename):
    matches = [f for f in files if f.rsplit("/", 1)[-1] == basename]
    return min(matches, key=len) if matches else None
