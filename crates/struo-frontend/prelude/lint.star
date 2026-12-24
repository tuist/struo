def _lint_paths(ctx):
    directory = ctx["build_dir"] + "/lint"
    return {
        "directory": directory,
        "sarif": directory + "/report.sarif",
        "native": directory + "/native-results.json",
        "results": directory + "/lint_results.json",
    }

def _lint_provider(ctx, analyzer, paths, inputs, command, native_results = [], target_kind = None, cacheable = True):
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": target_kind or (analyzer + "_lint"),
        "affected_inputs": inputs,
        "lint_info": {
            "schema": "struo.lint_info.v1",
            "target": ctx["label"]["id"],
            "analyzer": {
                "type": analyzer,
                "display_name": analyzer,
                "metadata": {},
            },
            "command": command,
            "outputs": {
                "sarif": paths["sarif"],
                "results": paths["results"],
                "native_results": native_results,
                "logs": [],
            },
            "scope": {
                "requested": glob(ctx["srcs"]),
            },
            "execution": {
                "cacheable": cacheable,
                "run_from_workspace_root": True,
            },
            "metadata": {},
        },
    }

# The programs the targets in `tools` provide, by name.
def _sarif_lint_tools(ctx):
    programs = {}
    inputs = []
    for dep in (ctx.get("deps_by_role") or {}).get("tools") or []:
        executable = dep["executable"]
        named = dep.get("tool_executables") or {dep["label_id"].split("/")[-1]: executable["path"]}
        for name, path in named.items():
            if programs.get(name, path) != path:
                _diagnostic_fail("sarif_lint.duplicate_tool", "tools", "Two targets in `tools` provide `" + name + "`", "Remove one of them from `tools`")
            programs[name] = path
        inputs.extend([dep["artifact_root"]] if dep.get("artifact_root") else [executable["path"]] + (executable.get("runtime_files") or []))
    return programs, _unique(inputs)

def _sarif_lint_argument(ctx, argument, sources, report):
    if argument == "$(SRCS)":
        return sources
    expanded = argument.replace("$(REPORT)", execution_path(report))
    if "$(SRCS)" in expanded:
        _diagnostic_fail("sarif_lint.sources", "command", "`" + argument + "` in " + ctx["label"]["id"] + " joins `$(SRCS)` with other text", "Make `$(SRCS)` an argument of its own, or name the directory to check")
    return [expanded]

def _sarif_lint_impl(ctx):
    command = _configured_attr(ctx, "command", [])
    if not command:
        _diagnostic_fail("sarif_lint.command", "command", ctx["label"]["id"] + " has an empty `command`", "Set `command` to the linter and its arguments, such as `[\"ruff\", \"check\", \"--output-format\", \"sarif\", \"$(SRCS)\"]`")
    paths = _lint_paths(ctx)
    cwd = _configured_attr(ctx, "cwd", ".")
    sources = _ordered_glob(ctx["srcs"])
    inputs = _unique(sources + _file_globs(_configured_attr(ctx, "data", [])))
    programs, tool_inputs = _sarif_lint_tools(ctx)
    env = {}
    home = ctx["scratch_dir"] + "/home"
    declared = command[0] in programs
    if declared:
        program = execution_path(programs[command[0]])
        directories = _unique([execution_path(_parent_dir(path)) for path in programs.values()])
        windows = host_os() == "windows"
        env["HOME"] = execution_path(home)
        env["PATH"] = (";" if windows else ":").join(directories + (["C:\\Windows\\System32"] if windows else ["/usr/bin", "/bin"]))
    else:
        program = _resolve_host_executable(command[0] if "/" not in command[0] else _package_relative(ctx, command[0]))
        if not program:
            _diagnostic_fail("sarif_lint.program", "command", ctx["label"]["id"] + " runs `" + command[0] + "`, which " + ("none of its `tools` provide" if programs else "is not installed on this computer"), "Declare the program with `github_release` and name that target in `tools`" + ("; they provide " + ", ".join(["`" + name + "`" for name in sorted(programs)]) if programs else ""))
    env.update(_configured_attr(ctx, "env", {}))

    # A linter that runs in another directory cannot resolve workspace paths.
    named_sources = sources if cwd == "." else [execution_path(source) for source in sources]
    argv = [program]
    for argument in command[1:]:
        argv.extend(_sarif_lint_argument(ctx, argument, named_sources, paths["sarif"]))
    analyzer = command[0].split("/")[-1]
    if ctx["verb"] == "lint":
        findings = _configured_attr(ctx, "findings_exit_code", 1)
        run_action(
            display_name = "Lint with " + analyzer + " · " + ctx["label"]["name"],
            source_files = _action_source_files(inputs),
            argv = argv,
            inputs = inputs + tool_inputs,
            outputs = [paths["sarif"]],
            clean_paths = [paths["sarif"]],
            create_dirs = [paths["directory"]] + ([home] if declared else []),
            cwd = cwd,
            env = env,
            success_exit_codes = _unique([0, findings]),
            # Nothing tells when a program of this computer changes.
            cacheable = declared,
            inherit_parent_env = not declared,
            toolchain_identity = "struo.sarif_lint.v1",
            identifier = ctx["label"]["id"] + ":lint",
            **({} if any(["$(REPORT)" in argument for argument in command]) else {"stdout": paths["sarif"]})
        )
    return _lint_provider(ctx, analyzer, paths, inputs, {"argv": argv, "env": env, "cwd": cwd}, target_kind = "sarif_lint", cacheable = declared)

sarif_lint = target_kind(
    docs = "Runs any linter that writes a SARIF report and gives its findings to `struo lint`.",
    attrs = [
        attr("command", "list<string>", required = True, docs = "The linter and its arguments, run without a shell. `$(SRCS)` is every file in `srcs`, each its own argument, and `$(REPORT)` the file the report goes to. Without `$(REPORT)`, the report is what the command prints."),
        attr("tools", "list<string>", default = "[]", docs = "Targets that provide the linter and the programs it runs, such as a `github_release`. A linter that none provides comes from this computer and runs every time.", configurable = False),
        attr("data", "list<string>", default = "[]", docs = "Other files the linter reads, such as its configuration.", configurable = False),
        attr("findings_exit_code", "int", default = "1", docs = "Exit code that means the linter ran and found problems. Every other code except 0 is a failure.", configurable = False),
        attr("cwd", "string", default = "\".\"", docs = "Directory to run in, from the workspace root.", configurable = False),
        attr("env", "map<string, string>", default = "{}", docs = "Environment variables for the command. With `tools`, PATH holds only their directories and the system directories, and HOME is a private directory."),
    ],
    deps = [dep("tools", ["struo_executable"], "Targets named in `tools`.", attribute = True, host = True)],
    providers = ["struo_lint_info"],
    verbs = [verb("lint", ["default", "lint_results"])],
    source_references = [source_reference("OASIS", "sarif-v2.1.0", "https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html", "Confirm the report format a linter must write.")],
    examples = [example("sarif-lint-minimal", name = "Lint with a declared tool", use_when = "You want cached findings from a linter that can write SARIF, such as Ruff, ESLint, golangci-lint, SwiftLint, detekt, RuboCop or Credo.")],
    impl = _sarif_lint_impl,
)
