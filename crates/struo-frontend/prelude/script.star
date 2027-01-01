# Scripts as targets. `script_file` is the target a script's path stands for:
# graph loading creates it from the script's `# struo` lines. `script` gives
# that target a name in a manifest.

_SCRIPT_TOOL_SHELLS = ["sh", "bash"]
_SCRIPT_TOOL_SHELL_DIRECTORIES = ["", "/bin", "/usr/bin"]

_SCRIPT_EXAMPLES = [
    example(
        "script-minimal",
        name = "Build a script and read its output",
        use_when = "Use this when a script already does the work and other targets need what it writes.",
    ),
]

def _script_unsupported(attribute, header, message, repair):
    _diagnostic_fail("unsupported_script_header", attribute, "`# struo " + header + "` " + message, repair)

def _script_file_impl(ctx):
    attrs = ctx["attr"]
    path = attrs["path"]
    cwd = attrs.get("cwd") or "."
    outputs = attrs.get("outputs") or []
    uses = attrs.get("uses") or []
    lockfiles = ["package-lock.json"] if any([use.startswith("npm:") for use in uses]) else []
    if ctx["verb"] == "affected-inputs":
        return {"affected_inputs": attrs["inputs"] + lockfiles, "affected_input_patterns": attrs.get("input_patterns") or []}
    if attrs.get("output_symlinks"):
        _script_unsupported("output_symlinks", "output-symlinks", "does not work in the graph yet", "Run the script itself, or remove the line from `" + path + "`")
    execution = ctx.get("execution")
    if attrs.get("remote") and not execution:
        _script_unsupported("remote", "remote", "applies only when the script runs itself", "Pass `--remote` to `struo build` to run the graph remotely, or run `" + path + "` itself")

    tools = attrs.get("tools") or {}

    # The key holds the runtime's name, because its path differs between
    # computers. A script with tools has no `PATH` to find the name on. Another
    # machine gets only the variables the script lists.
    elsewhere = execution != None and (execution.get("executor") or execution.get("provider")) != "local"
    requested = attrs["runtime"]
    resolved = "/bin/" + requested if uses and requested in _SCRIPT_TOOL_SHELLS else requested if elsewhere else _resolve_host_executable(requested)
    if not resolved:
        _diagnostic_fail("script_runtime_not_found", "runtime", "`" + path + "` runs with `" + requested + "`, which was not found", "Install `" + requested + "` or fix the first line of the script")
    runtime = resolved if tools or uses or "/" in requested or "\\" in requested else requested
    listed = {}
    for name in attrs.get("env") or []:
        value = host_env(name, preserve_absence = True)
        if value != None:
            listed[name] = value
    env = {} if elsewhere or uses else {"PATH": execution_env("PATH"), "HOME": execution_env("HOME")}
    env.update(listed)

    identity = ["struo.script.v1", requested]
    fingerprints = attrs.get("fingerprints") or []
    fingerprint_env = {"PATH": host_env("PATH"), "HOME": host_env("HOME")} if fingerprints and not elsewhere else {}
    fingerprint_env.update(listed)
    for command in fingerprints:
        answer = host_command(
            [host_which("sh"), "-c", command],
            env = fingerprint_env,
            cwd = workspace_root() + ("" if cwd == "." else "/" + cwd),
            merge_stderr = True,
        )
        identity.append(command + "\x00" + content_sha256(answer))

    directory, _, program = requested.rpartition("/")
    if (tools or uses) and (program not in _SCRIPT_TOOL_SHELLS or directory not in _SCRIPT_TOOL_SHELL_DIRECTORIES):
        _script_unsupported("tools", "tool", "needs a script that runs with `sh` or `bash`, not `" + requested + "`", "Call the interpreter from an `sh` script")
    tool_inputs = _artifact_tool_inputs(ctx, tools, env)
    if uses:
        root = _script_environment_impl(ctx)["artifact_root"]
        tool_inputs.append(root)
        env["PATH"] = execution_path(root + "/bin")
        if not elsewhere or not execution.get("environment"):
            env["STRUO_TOOL_SANDBOX_V3"] = "{}"

    inputs = attrs["inputs"] + glob(attrs.get("input_patterns") or [], workspace_relative = True)
    needed = [output for dep in ctx["deps"] for output in dep.get("files") or []]
    run_action(
        display_name = "Run " + path,
        argv = [runtime] + (attrs.get("runtime_args") or []) + [execution_path(path)],
        inputs = _unique(inputs + needed + tool_inputs),
        outputs = outputs,
        cwd = None if cwd == "." else cwd,
        env = env,
        cacheable = not attrs.get("uncached"),
        toolchain_identity = "\x00".join(identity),
        identifier = ctx["label"]["id"] + ":script",
        source_files = _action_source_files(inputs),
    )
    provider = {
        "label_id": ctx["label"]["id"],
        "target_kind": "script_file",
        "user_command": True,
        "files": outputs,
        "affected_inputs": inputs + lockfiles,
    }
    if outputs:
        provider["default_output"] = outputs[0]
    return provider

script_file = target_kind(
    docs = "A script named by its path. Struo creates this target from the script's `# struo` lines, so a manifest never declares it. Use `script` to give it a name.",
    attrs = [
        attr("path", "string", required = True, docs = "The script, relative to the workspace.", configurable = False),
        attr("runtime", "string", required = True, docs = "The program from the script's first line.", configurable = False),
        attr("runtime_args", "list<string>", default = "[]", docs = "Arguments that the first line passes to the program.", configurable = False),
        attr("inputs", "list<string>", required = True, docs = "Files the script reads, with the script itself.", configurable = False),
        attr("input_patterns", "list<string>", default = "[]", docs = "Patterns of files the script reads.", configurable = False),
        attr("outputs", "list<string>", default = "[]", docs = "Files and directories the script writes.", configurable = False),
        attr("env", "list<string>", default = "[]", docs = "Environment variables the script reads.", configurable = False),
        attr("cwd", "string", docs = "Directory the script runs in.", configurable = False),
        attr("fingerprints", "list<string>", default = "[]", docs = "Commands whose output is part of the cache key.", configurable = False),
        attr("tools", "map<string, string>", default = "{}", docs = "Variables that hold the path of a built target, with that target.", configurable = False),
        attr("uses", "list<string>", default = "[]", docs = "Programs to provision on the script's private PATH.", configurable = False),
        attr("uncached", "bool", default = "false", docs = "Run the script every time.", configurable = False),
        attr("remote", "string", docs = "Provider the script names for remote execution when it runs itself.", configurable = False),
        attr("output_symlinks", "string", docs = "How the script keeps symbolic links when it runs itself.", configurable = False),
    ],
    deps = [
        dep("deps", ["files"], "Scripts this one needs."),
        dep("artifact_tools", ["artifact"], "Targets named by `# struo tool`."),
    ],
    providers = ["files", "script_action"],
    verbs = [verb("build", ["default"]), verb("affected-inputs", [])],
    examples = _SCRIPT_EXAMPLES,
    impl = _script_file_impl,
)

def _script_impl(ctx):
    provider = dict(ctx["deps_by_role"]["path"][0])
    provider["alias_of"] = provider.get("label_id") or ""
    return provider

script = target_kind(
    docs = "Names a script, so that you can build it by that name and other targets can read its outputs. The script's `# struo` lines declare its inputs, outputs, environment, and the scripts it needs.",
    attrs = [
        attr("path", "string", required = True, docs = "The script, relative to the workspace, such as `scripts/build.sh`. Start with `./` for a path relative to the package.", configurable = False),
    ],
    deps = [dep("path", ["script_action"], "The script named in `path`.", max_count = 1, attribute = True, forwards = True)],
    providers = ["files", "script_action"],
    verbs = [verb("build", ["default"])],
    examples = _SCRIPT_EXAMPLES,
    impl = _script_impl,
)
