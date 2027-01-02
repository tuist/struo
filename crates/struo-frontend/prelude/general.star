# Target kinds that are not tied to a toolchain: generating files with a
# command, grouping files, and naming other targets.

def _general_label_id(package, entry):
    if "/" not in entry and not entry.startswith("."):
        entry = "./" + entry
    if entry.startswith("./") or entry.startswith("../"):
        parts = package.split("/") if package else []
        for part in entry.split("/"):
            if part == "..":
                if parts:
                    parts.pop()
            elif part and part != ".":
                parts.append(part)
        return "/".join(parts)
    return entry

def _general_package_path(ctx, entry):
    path = entry[2:] if entry.startswith("./") else entry
    package = ctx["label"]["package"]
    return package + "/" + path if package else path

# `source_tree_paths` maps each generated file to the workspace path it
# stands for in the source tree, so a consumer that stages its sources can
# place it next to the files it is compiled with.
def _general_files_provider(ctx, files, source_tree_paths = {}):
    tree_paths = {}
    for dep in ctx["deps_by_role"].get("srcs") or []:
        tree_paths.update(dep.get("source_tree_paths") or {})
    tree_paths.update(source_tree_paths)
    return {
        "label_id": ctx["label"]["id"],
        "files": files,
        "affected_inputs": [path for path in files if not path.startswith(".struo/")],
        "source_tree_paths": {path: tree_paths[path] for path in files if path in tree_paths},
    }

def _filegroup_impl(ctx):
    provider = _general_files_provider(ctx, _ordered_glob(ctx["srcs"]))
    provider["target_kind"] = "filegroup"
    return provider

filegroup = target_kind(
    docs = "Names a group of files: the files `srcs` matches and the files of the targets it names. Targets that accept targets in `srcs` receive them all.",
    attrs = [],
    deps = [dep("srcs", ["files"], "Targets named in `srcs` whose files join the group.")],
    providers = ["files"],
    verbs = [verb("build", ["default"])],
    source_references = [
        source_reference(
            "Bazel",
            "filegroup",
            "https://bazel.build/reference/be/general#filegroup",
            "Use when a Bazel package names a set of source or generated files for other targets.",
        ),
    ],
    examples = [
        example(
            "filegroup-minimal",
            name = "Group generated and checked-in files",
            use_when = "Use this when several targets read the same set of files, some of which another target generates.",
        ),
    ],
    impl = _filegroup_impl,
)

def _genrule_shell(ctx):
    requested = _configured_attr(ctx, "shell", "")
    if requested:
        if _genrule_foreign_shell(requested):
            return requested if requested.startswith("/") else _genrule_foreign_shell(requested)
        return _resolve_host_executable(requested) or fail(ctx["label"]["id"] + ": genrule shell `" + requested + "` was not found")
    if host_os() == "windows":
        fail(ctx["label"]["id"] + ": genrule needs a POSIX shell; set `shell` to the path of `bash` or `sh`")
    return _genrule_foreign_shell("bash") or host_which_optional("bash") or host_which("sh")

# Where another system keeps the shell. This machine's own path, such as
# Linux's /usr/bin/bash, need not exist there.
def _genrule_foreign_shell(name):
    machine = execution_platform()
    system = machine["os"] if machine else ""
    if not machine:
        # A provider can be asked for a system without naming its architecture.
        platform = ((execution_context() or {}).get("properties") or {}).get("platform") or {}
        for key, value in platform.items():
            if key.lower() == "osfamily":
                system = {"darwin": "macos", "osx": "macos"}.get(value.lower(), value.lower())
    return "/bin/" + name if system and system != host_os() else None

def _genrule_single(ctx, name, values):
    if len(values) != 1:
        fail(ctx["label"]["id"] + ": `" + name + "` needs exactly one file, but there are " + str(len(values)) + ": " + " ".join(values))
    return values[0]

def _genrule_label_files(ctx, label, sources, outs, by_label):
    path = _general_package_path(ctx, label)
    if path in sources or path in outs:
        return [path]
    label_id = _general_label_id(ctx["label"]["package"], label)
    if label_id in by_label:
        return by_label[label_id]
    known = sorted([entry for entry in by_label.keys()])
    fail(ctx["label"]["id"] + ": `" + label + "` in `cmd` is not a file in `srcs` or `outs` or a target in `srcs` or `tools`" + (" (targets: " + ", ".join(known) + ")" if known else ""))

def _genrule_expand(ctx, cmd, sources, outs, by_label):
    out = []
    i = 0
    n = len(cmd)
    for _ in range(n + 1):
        if i >= n:
            break
        c = cmd[i]
        if c != "$":
            out.append(c)
            i += 1
            continue
        if i + 1 >= n:
            fail(ctx["label"]["id"] + ": `cmd` ends with `$`; write `$$` for a literal dollar sign")
        nxt = cmd[i + 1]
        if nxt == "$":
            out.append("$")
            i += 2
        elif nxt == "<":
            if not sources and ctx["srcs"]:
                fail(ctx["label"]["id"] + ": `cmd` uses `$<`, but no file matches `srcs`: " + ", ".join(["`" + entry + "`" for entry in ctx["srcs"]]))
            out.append(_genrule_single(ctx, "$<", sources))
            i += 2
        elif nxt == "@":
            out.append(_genrule_single(ctx, "$@", outs))
            i += 2
        elif nxt == "(":
            close = cmd.find(")", i + 2)
            if close < 0:
                fail(ctx["label"]["id"] + ": `cmd` has an unclosed `$(`")
            expression = cmd[i + 2:close].strip()
            parts = expression.split(" ", 1)
            function = parts[0]
            argument = parts[1].strip() if len(parts) > 1 else ""
            if function in ["location", "execpath", "rootpath"] and argument:
                out.append(_genrule_single(ctx, "$(" + expression + ")", _genrule_label_files(ctx, argument, sources, outs, by_label)))
            elif function in ["locations", "execpaths", "rootpaths"] and argument:
                out.append(" ".join(_genrule_label_files(ctx, argument, sources, outs, by_label)))
            elif expression == "SRCS":
                out.append(" ".join(sources))
            elif expression == "OUTS":
                out.append(" ".join(outs))
            elif expression == "RULEDIR":
                out.append(ctx["build_dir"])
            elif expression == "@D":
                out.append(_parent_dir(outs[0]) if len(outs) == 1 else ctx["build_dir"])
            else:
                fail(ctx["label"]["id"] + ": `cmd` uses `$(" + expression + ")`, which genrule does not define; supported are $(location x), $(locations x), $(execpath x), $(execpaths x), $(SRCS), $(OUTS), $(RULEDIR) and $(@D). Write `$$` for a literal dollar sign")
            i = close + 1
        else:
            fail(ctx["label"]["id"] + ": `cmd` uses `$" + nxt + "`; write `$$" + nxt + "` for a shell variable, or use $<, $@, or $(...)")
    return "".join(out)

_GENRULE_SHELL_SPECIAL = " \t\n\"'`$\\;&|<>()*?[]{}#~!"

# `cmd` substitutes paths unquoted, as Bazel does, so a path with a character
# the shell treats specially would split or run as a command.
def _genrule_check_path(ctx, path):
    for c in path.elems():
        if c in _GENRULE_SHELL_SPECIAL:
            _diagnostic_fail(
                "genrule_unsafe_path",
                "srcs",
                ctx["label"]["id"] + ": path `" + path + "` contains `" + c + "`, which the shell running `cmd` would interpret",
                "Rename the file so its path has no spaces or shell characters, or leave it out of `srcs` and `outs`",
            )

def _genrule_tool_files(dep):
    executable = dep.get("executable") or {}
    if executable.get("path"):
        return [executable["path"]], _unique([executable["path"]] + (executable.get("runtime_files") or []))
    files = dep.get("files") or []
    if dep.get("binary"):
        files = [dep["binary"]]
    if not files:
        fail("genrule tool `" + (dep.get("label_id") or "?") + "` provides no executable or files")
    return files, files

def _genrule_impl(ctx):
    outs_attr = _configured_attr(ctx, "outs", [])
    if not outs_attr:
        fail(ctx["label"]["id"] + ": genrule needs at least one entry in `outs`")
    executable = _configured_attr(ctx, "executable", False)
    if executable and len(outs_attr) != 1:
        _diagnostic_fail("genrule_executable_outputs", "outs", "An executable genrule needs exactly one output", "List one file in `outs` or set `executable = False`")
    bash = _configured_attr(ctx, "cmd_bash", "")
    command = bash or _configured_attr(ctx, "cmd", "")
    if not command:
        _diagnostic_fail("genrule_missing_command", "cmd", "A genrule needs a command", "Set `cmd` or `cmd_bash` to a command that writes `outs`")
    shell = (_genrule_foreign_shell("bash") or host_which("bash")) if bash else _genrule_shell(ctx)
    path = ":".join(_unique([_parent_dir(shell), "/usr/local/bin", "/usr/bin", "/bin"]))
    env = {"PATH": path}
    env.update(_configured_attr(ctx, "env", {}))
    if ctx["verb"] == "run":
        binary = ctx["build_dir"] + "/" + outs_attr[0]
        run_dir = ctx["build_dir"] + "/run"
        log = run_dir + "/stdout.log"
        prepare_path(run_dir, kind = "directory")
        run_action(
            display_name = "Run " + ctx["label"]["name"],
            argv = [binary] + ((ctx.get("run") or {}).get("args") or []),
            inputs = [binary],
            outputs = [run_dir, log],
            stdout = log,
            stderr = log,
            env = env,
            cacheable = False,
            toolchain_identity = "struo.genrule.run.v1\x00" + binary,
            identifier = ctx["label"]["id"] + ":run",
        )
        write_path(run_dir + "/run.json", _run_result_json(ctx["label"]["id"]))
        return _struo_executable_fields(binary)

    outs = [declare_output(name) for name in outs_attr]
    ruledir = ctx["build_dir"] + "/.generated" if executable else ctx["build_dir"]
    generated = [ruledir + "/" + outs_attr[0]] if executable else outs
    sources = _ordered_glob(ctx["srcs"])
    by_label = {}
    for name, output in zip(outs_attr, generated):
        by_label[_general_label_id(ctx["label"]["package"], "./" + name)] = [output]
    for dep in ctx["deps_by_role"].get("srcs") or []:
        if dep.get("label_id"):
            by_label[dep["label_id"]] = dep.get("files") or []
    tool_inputs = []
    for dep in ctx["deps_by_role"].get("tools") or []:
        paths, inputs = _genrule_tool_files(dep)
        if dep.get("label_id"):
            by_label[dep["label_id"]] = paths
        tool_inputs.extend(inputs)
    for paths in [sources, outs] + by_label.values():
        for candidate in paths:
            _genrule_check_path(ctx, candidate)
    command = _genrule_expand(dict(ctx, build_dir = ruledir), command, sources, generated, by_label)
    run_action(
        display_name = "Generate " + ", ".join(outs_attr) + " · " + ctx["label"]["name"],
        argv = [shell, "-c", command],
        inputs = _unique(sources + tool_inputs),
        outputs = generated,
        clean_paths = generated,
        create_dirs = _unique([_parent_dir(out) for out in generated]),
        env = env,
        toolchain_identity = "struo.genrule.v1\x00" + shell,
        identifier = ctx["label"]["id"] + ":genrule",
        source_files = _action_source_files(sources),
    )
    provider = _general_files_provider(ctx, outs, {out: _general_package_path(ctx, name) for out, name in zip(outs, outs_attr)})
    if executable:
        copy_path(generated[0], outs[0], kind = "executable_file")
        provider.update(_struo_executable_fields(outs[0]))
    provider["target_kind"] = "genrule"
    provider["user_command"] = True
    provider["default_output"] = outs[0]
    provider["affected_inputs"] = [path for path in sources if not path.startswith(".struo/")]
    return provider

genrule = target_kind(
    docs = "Runs a shell command that reads `srcs` and writes `outs`, with Bazel's `$(location)`, `$<`, `$@`, `$(SRCS)`, `$(OUTS)` and `$(RULEDIR)` substitutions. Targets that accept targets in `srcs` receive its `outs`.",
    attrs = [
        attr("outs", "list<string>", required = True, docs = "Files the command writes, relative to the target's output directory. `$@` is the only one when there is one; `$(OUTS)` lists them all.", configurable = False),
        attr("cmd", "string", required_unless = "cmd_bash", docs = "Command run by the shell from the workspace root unless `cmd_bash` is set. `$(location x)` and `$(execpath x)` give the path of one file or target `x` in `srcs`, `outs` or `tools`; `$(locations x)` gives all of a target's files; `$<` is the only source and `$@` the only output; `$(SRCS)`, `$(OUTS)`, `$(RULEDIR)` and `$(@D)` as in Bazel. Write `$$` for a literal dollar sign."),
        attr("cmd_bash", "string", docs = "Bash command. Takes precedence over `cmd` and `shell`. Supply at least one of `cmd` and `cmd_bash`."),
        attr("executable", "bool", default = "false", configurable = False, enables_verb = "run", enables_provider = "struo_executable", docs = "Make the sole output executable for `struo run` and `tools`."),
        attr("tools", "list<string>", default = "[]", docs = "Targets the command runs, such as a binary built in this workspace. `$(location x)` gives the path of its executable.", configurable = False),
        attr("shell", "string", docs = "Shell that runs `cmd`. Defaults to `bash`, then `sh`, found on PATH.", configurable = False),
        attr("env", "map<string, string>", default = "{}", docs = "Environment variables for the command. PATH defaults to the shell's directory and the system directories."),
    ],
    deps = [
        dep("srcs", ["files"], "Targets named in `srcs` whose files the command reads."),
        dep("tools", [], "Targets named in `tools`, built for the host before the command runs.", attribute = True, host = True),
    ],
    providers = ["files", "struo_executable"],
    verbs = [verb("build", ["default"]), verb("run", ["default"], ["default"])],
    source_references = [
        source_reference(
            "Bazel",
            "genrule",
            "https://bazel.build/reference/be/general#genrule",
            "Use when a Bazel package generates files with a shell command.",
        ),
    ],
    examples = [
        example(
            "genrule-minimal",
            name = "Generate a file with a command",
            use_when = "Use this when a command generates a file that another target compiles or reads.",
        ),
    ],
    impl = _genrule_impl,
)

def _alias_impl(ctx):
    actual = ctx["deps_by_role"].get("actual") or []
    provider = dict(actual[0]) if actual else {}
    provider["alias_of"] = provider.get("label_id") or ""
    return provider

alias = target_kind(
    docs = "Another name for one target. Building, running or testing the alias does that to `actual`, and depending on the alias depends on `actual`.",
    attrs = [
        attr("actual", "string", required = True, docs = "The target this name stands for, such as `./app` or `tools/gen`.", configurable = False),
    ],
    deps = [dep("actual", [], "The target named in `actual`.", max_count = 1, attribute = True, forwards = True)],
    providers = [],
    verbs = [verb("build", ["default"])],
    source_references = [
        source_reference(
            "Bazel",
            "alias",
            "https://bazel.build/reference/be/general#alias",
            "Use when a Bazel package gives another target a second name.",
        ),
    ],
    examples = [
        example(
            "alias-minimal",
            name = "Second name for a target",
            use_when = "Use this when a target should also be reachable under another name, such as a stable name for a moved target.",
        ),
    ],
    impl = _alias_impl,
)

def _test_suite_impl(ctx):
    return {"label_id": ctx["label"]["id"], "target_kind": "test_suite"}

test_suite = target_kind(
    docs = "Names a set of tests. `struo test` on the suite runs every test in `tests`, including the tests of suites it lists. Without `tests`, the suite holds every test of its package whose `labels` do not include `manual`. `tags` matches labels and the test's size when its kind declares one.",
    attrs = [
        attr("tests", "list<string>", default = "[]", docs = "Test targets or other suites, such as `./unit_test`. Empty takes every test of the package not labeled `manual`.", configurable = False),
        attr("tags", "list<string>", default = "[]", docs = "Label filters for the tests the suite holds directly, such as `[\"small\", \"-flaky\"]`: a test needs every plain or `+` label and none of the `-` ones. Tests inside listed suites are not filtered again.", configurable = False),
    ],
    deps = [dep("tests", [], "The targets named in `tests`, or the package's tests when it is empty, after the `tags` filter.", attribute = True, forwards = True, default_verb = "test", label_filter = "tags")],
    providers = [],
    verbs = [verb("build", ["default"])],
    source_references = [
        source_reference(
            "Bazel",
            "test_suite",
            "https://bazel.build/reference/be/general#test_suite",
            "Use when a Bazel package groups tests to run together.",
        ),
    ],
    examples = [
        example(
            "test-suite-minimal",
            name = "Run several tests together",
            use_when = "Use this when one name should run a fixed set of tests.",
        ),
    ],
    impl = _test_suite_impl,
)
