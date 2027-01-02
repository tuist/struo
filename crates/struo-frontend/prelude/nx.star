_NX_NODE_TOOL = tool("node", executables = ["node"])
_NX_TOOL = tool("nx", executables = ["nx"])

_NX_DEFAULT_TASKS = ["build", "test", "lint"]

# Executor names that resolve to `nx:run-commands` behavior: a resolved shell
# command that Struo can run directly without going through `nx run`. Nx's own
# aliases and the historical `@nrwl/*` names all land here.
_NX_RUN_COMMANDS_EXECUTORS = {
    "nx:run-commands": True,
    "@nx/run-commands:run-commands": True,
    "@nrwl/run-commands:run-commands": True,
    "@nrwl/workspace:run-commands": True,
    "@nx/workspace:run-commands": True,
}

# The run-script executor exposes a package.json script. Nx resolves the exact
# invocation (respecting the workspace's package manager) at graph-load time
# and exposes it as `metadata.runCommand`, so Struo can treat these as
# single-command run-commands tasks.
_NX_RUN_SCRIPT_EXECUTORS = {
    "nx:run-script": True,
    "@nx/run-script:run-script": True,
    "@nrwl/run-script:run-script": True,
}

def _nx_attr(ctx, name, default):
    return _configured_attr(ctx, name, default)

def _nx_env():
    return {"NX_TUI": "false", "NO_COLOR": "1", "CI": "1"}

def _nx_node(ctx):
    requested = _nx_attr(ctx, "node", "node")
    resolved = _resolve_host_executable(requested)
    if not resolved:
        fail(ctx["label"]["id"] + ": Node.js executable `" + requested + "` was not found")
    return resolved

# Prefer the workspace-local install so we run the exact nx version pinned in
# package.json. Its package.json `bin` names the script, which moved across Nx
# versions; `.bin/nx` can be a pnpm shell shim, from whose directory Node.js
# cannot resolve Nx's own modules. Fall back to nx on PATH so a repo without
# node_modules but with a globally installed nx still loads its graph.
def _nx_binary(ctx):
    manifest = workspace_root() + "/node_modules/nx/package.json"
    if host_file_exists(manifest):
        declared = json_decode(host_file_read(manifest)).get("bin")
        if type(declared) == type({}):
            declared = declared.get("nx")
        if type(declared) == type("") and declared:
            resolved = _resolve_host_executable("node_modules/nx/" + declared.removeprefix("./"))
            if resolved:
                return resolved
    for candidate in ["node_modules/nx/bin/nx.js", "node_modules/.bin/nx"]:
        resolved = _resolve_host_executable(candidate)
        if resolved:
            return resolved
    resolved = _resolve_host_executable("nx")
    if resolved:
        return resolved
    fail(ctx["label"]["id"] + ": nx was not found; install it in the workspace (`npm install`) or make `nx` available on PATH")

def _nx_env_with_path(env, node, cwd = ".", host_path = False):
    merged = dict(env)
    merged["PATH"] = _javascript_task_path(node, cwd, host_path)
    return merged

_NX_GRAPH_OUTPUT = ".nx/struo-workspace-graph.json"
_NX_OUTPUT_TOKEN_NAMES = ["options", "project", "projectName", "projectRoot"]

_NX_PROJECT_GRAPH = """
const fs = require('node:fs');
const path = require('node:path');
const nxPath = fs.realpathSync(process.argv[1]);
const outputTokenNames = JSON.parse(process.argv[3]);
const nxRequire = require('node:module').createRequire(nxPath);
const dotenvLoader = path.join(path.dirname(nxPath), '../src/utils/dotenv.js');
if (fs.existsSync(dotenvLoader)) {
  nxRequire(dotenvLoader).loadRootEnvFiles(process.cwd());
} else {
  for (const file of ['.local.env', '.env.local', '.env']) {
    nxRequire('dotenv-expand').expand(nxRequire('dotenv').config({ path: file }));
  }
}
nxRequire('../src/project-graph/project-graph').createProjectGraphAsync({ exitOnError: true }).then(graph => {
  fs.mkdirSync(path.dirname(process.argv[2]), { recursive: true });
  const { readNxJson } = nxRequire('../src/config/nx-json');
  const resolvedOutputs = Object.create(null);
  let getOutputs;
  for (const [project, node] of Object.entries(graph.nodes)) {
    for (const [target, config] of Object.entries(node.data.targets ?? {})) {
      if (!config.outputs?.some(output => typeof output === 'string' &&
        output.split('{').slice(1).some(part => {
          const [head, ...fallbacks] = part.split('}', 1)[0].split('??');
          return head.includes(',') || (fallbacks.length && outputTokenNames.includes(head.trim().split('.', 1)[0]));
        }))) continue;
      getOutputs ??= nxRequire('../src/tasks-runner/utils').getOutputsForTargetAndConfiguration;
      (resolvedOutputs[project] ??= Object.create(null))[target] = config.outputs.flatMap(output => {
        // Older Nx validates workspace tokens before stripping negation.
        const negated = typeof output === 'string' && output.startsWith('!');
        const bare = negated ? output.slice(1) : output;
        // Nx rejects legacy paths without a leading interpolation token, even
        // when Struo can resolve the tokens they contain.
        if (typeof bare === 'string' && !bare.startsWith('{')) return [{ template: output }];
        const single = { ...node, data: { ...node.data, targets: {
          ...node.data.targets, [target]: { ...config, outputs: [bare] },
        } } };
        return getOutputs({ project, target, configuration: config.defaultConfiguration }, {}, single)
          .map(pattern => negated ? '!' + pattern : pattern);
      });
    }
  }
  fs.writeFileSync(process.argv[2], JSON.stringify({ graph, namedInputs: readNxJson(process.cwd())?.namedInputs ?? {}, resolvedOutputs }));
  // Nx plugin workers can keep the graph process alive after it completes.
  process.exit(0);
}).catch(error => { console.error(error); process.exit(1); });
"""

def _nx_load_graph(ctx):
    # A checked-in graph snapshot (`graph_file` attribute) skips the live
    # project-graph API invocation entirely. Bundled starters and CI-only workspaces
    # use it to prove the target kind loads without an installed Node.js and
    # `node_modules/nx`.
    graph_file = _nx_attr(ctx, "graph_file", "")
    if graph_file:
        raw = host_file_read(workspace_root() + "/" + graph_file)
        return json_decode(raw)
    node = _nx_node(ctx)
    nx_binary = _nx_binary(ctx)
    # The display graph prunes external nodes needed by plugin executors.
    argv = [node, "-e", _NX_PROJECT_GRAPH, nx_binary, _NX_GRAPH_OUTPUT, _json_encode(_NX_OUTPUT_TOKEN_NAMES)]
    host_command(
        argv,
        env = _nx_env_with_path(_nx_env(), node, host_path = True),
        cwd = workspace_root(),
    )
    raw = host_file_read(workspace_root() + "/" + _NX_GRAPH_OUTPUT)
    return json_decode(raw)

def _nx_sanitize(name):
    out = ""
    for ch in name.elems():
        if ch.isalnum() or ch == "_":
            out += ch
        else:
            out += "_"
    return out

def _nx_task_name(project, task):
    return _nx_sanitize(project) + "__" + _nx_sanitize(task)

def _nx_expand_output(project_root, project_name, template, options = {}):
    replaced = template
    for token in template.split("{")[1:]:
        key = token.split("}")[0]
        if key.startswith("options."):
            value = options
            for part in key.removeprefix("options.").split("."):
                value = value.get(part) if type(value) == type({}) else None
            if type(value) == type(""):
                replaced = replaced.replace("{" + key + "}", value)
    replaced = replaced.replace("{workspaceRoot}/", "")
    replaced = replaced.replace("{workspaceRoot}", "")
    replaced = replaced.replace("{projectRoot}", project_root or ".")
    replaced = replaced.replace("{projectName}", project_name)
    # Nx joins the parts with `path.posix.join`, which keeps a trailing slash
    # such as `outputPath: "dist/"`; the exclusion globs need the bare path.
    negated = replaced.startswith("!")
    bare = replaced.removeprefix("!")
    parts = []
    for part in bare.split("/"):
        if part == ".." and parts and parts[-1] != "..":
            parts.pop()
        elif part and part != ".":
            parts.append(part)
    absolute = bare.startswith("/")
    if not parts:
        return "/" if absolute else ("" if bare in ["", "./"] else ".")
    return ("!" if negated else "") + ("/" if absolute else "") + "/".join(parts)

def _nx_project_dependencies(graph_root):
    graph = graph_root.get("graph") or graph_root
    dependencies = graph.get("dependencies") or {}
    out = {}
    for source, edges in dependencies.items():
        upstream = []
        for edge in edges:
            target = edge.get("target") or ""
            if target and not target.startswith("npm:"):
                upstream.append(target)
        out[source] = _unique(upstream)
    return out

def _nx_workspace_input_patterns(data, workspace_inputs):
    named = dict(workspace_inputs)
    named.update(data.get("namedInputs") or {})
    pending = [entry for task in (data.get("targets") or {}).values() for entry in task.get("inputs") or []]
    seen = {}
    patterns = []
    for _ in range(len(named) + 1):
        if not pending:
            break
        next_entries = []
        for entry in pending:
            if type(entry) == type("") and entry in named:
                if entry not in seen:
                    seen[entry] = True
                    next_entries.extend(named[entry])
                continue
            pattern = entry.get("fileset", "") if type(entry) == type({}) else entry
            if type(pattern) == type("") and pattern.startswith("{workspaceRoot}/"):
                relative = pattern.removeprefix("{workspaceRoot}/")
                if any([token in relative for token in ["{", "(", "[", "\\"]]) or any(["**" in part and part != "**" for part in relative.split("/")]):
                    prefix = []
                    for part in relative.split("/"):
                        if any([token in part for token in ["*", "?", "{", "(", "[", "\\"]]):
                            break
                        prefix.append(part)
                    relative = "/".join(prefix + ["**/*"])
                patterns.append(relative)
        pending = next_entries
    return sorted(_unique(patterns))

def _nx_affected_deps(project_name, nodes, project_dependencies, emitted, project_inputs):
    pending = project_dependencies.get(project_name) or []
    seen = {project_name: True}
    out = []
    inherited_inputs = []
    for _ in range(len(nodes)):
        if not pending:
            break
        next_projects = []
        for project in pending:
            if project in seen:
                continue
            seen[project] = True
            root = (((nodes.get(project) or {}).get("data") or {}).get("root") or "")
            if project in emitted and root not in ["", "."]:
                out.append("./" + emitted[project])
            else:
                inherited_inputs.extend(project_inputs.get(project) or [])
                if root not in ["", "."]:
                    inherited_inputs.append(root + "/**/*")
                next_projects.extend(project_dependencies.get(project) or [])
        pending = next_projects
    return sorted(out), sorted(_unique(inherited_inputs))

# Upstream tasks for a task's `^` dependsOn entries, as Nx's task graph
# resolves them. A dependency project that lacks one of the targets stands in
# for the task itself: every upstream entry is applied again from that
# project's dependencies, not only the missing one.
def _nx_upstream_tasks(project_name, task_names, nodes, project_dependencies):
    pending = project_dependencies.get(project_name) or []
    seen = {project_name: True}
    out = []
    for _ in range(len(nodes)):
        if not pending:
            break
        next_projects = []
        for project in pending:
            if project in seen:
                continue
            seen[project] = True
            targets = ((nodes.get(project) or {}).get("data") or {}).get("targets") or {}
            for task_name in task_names:
                if task_name in targets:
                    out.append("./" + _nx_task_name(project, task_name))
            if [task_name for task_name in task_names if task_name not in targets]:
                next_projects.extend(project_dependencies.get(project) or [])
        pending = next_projects
    return out

def _nx_literal_dependency(entry, project_name, nodes):
    parts = []
    part = ""
    quoted = False
    for character in entry.elems():
        if character == '"':
            quoted = not quoted
        elif character == ":" and not quoted:
            parts.append(part)
            part = ""
        else:
            part += character
    parts.append(part)
    candidates = [(project_name, parts)] + [(":".join(parts[:end]), parts[end:]) for end in range(1, len(parts))]
    best = None
    for project, segments in candidates:
        targets = (((nodes.get(project) or {}).get("data") or {}).get("targets") or {})
        for end in range(len(segments), 0, -1):
            target = ":".join(segments[:end])
            if target not in targets:
                continue
            if end != len(segments) and ":".join(segments[end:]) not in (targets[target].get("configurations") or {}):
                continue
            rank = (project == project_name, len(project), len(target))
            if best == None or rank > best[0]:
                best = (rank, project, target, end == len(segments))
            break
    # Nx's dependsOn normalization rejoins the configuration suffix into
    # the target name. A configuration match alone does not create an edge.
    return (best[1], best[2]) if best and best[3] else None

# Translate one Nx `dependsOn` entry to task labels. Supports:
#   "build"                        - same project's build
#   "^build"                       - build on each upstream project
#   "tools:build"                  - build on an explicit project
#   {"target": "build", ...}       - explicit form; `projects` may be
#                                    "dependencies", "self", or a list of names
def _nx_dependencies_for_target(project_name, task_name, project_data, project_dependencies, nodes):
    depends_on = ((project_data.get("targets") or {}).get(task_name) or {}).get("dependsOn") or []
    out = []
    upstream = []
    for entry in depends_on:
        if type(entry) == type(""):
            if entry.startswith("^"):
                upstream.append(entry[1:])
            else:
                dependency = _nx_literal_dependency(entry, project_name, nodes)
                if dependency and dependency != (project_name, task_name):
                    out.append("./" + _nx_task_name(dependency[0], dependency[1]))
        elif type(entry) == type({}):
            target = entry.get("target") or ""
            projects = entry.get("projects")
            if not target:
                continue
            # Like Nx, a `projects` list wins over `dependencies`.
            if type(projects) == type([]):
                for project in projects:
                    if project == "self":
                        out.append("./" + _nx_task_name(project_name, target))
                    else:
                        out.append("./" + _nx_task_name(project, target))
            elif entry.get("dependencies") or projects == "dependencies":
                upstream.append(target)
            elif projects == None or projects == "self":
                out.append("./" + _nx_task_name(project_name, target))
    if upstream:
        out.extend(_nx_upstream_tasks(project_name, _unique(upstream), nodes, project_dependencies))
    return _unique(out)

# Extract the shell commands from an `nx:run-commands` executor task. Nx's
# schema accepts three shapes: `command` (a single string), `commands` (a list
# of strings), and `commands` (a list of `{command, ...}` dicts). We normalize
# all three into a plain list of strings that a POSIX shell can run in order.
def _nx_run_commands_from_options(options):
    if not options:
        return []
    command = options.get("command")
    if type(command) == type([]):
        command = " ".join(command)
    commands = [{"command": command}] if command else (options.get("commands") or [])
    args = options.get("args") or ""
    if type(args) == type([]):
        args = " ".join(args)
    out = []
    for entry in commands:
        forward = options.get("forwardAllArgs", True)
        inner = ""
        if type(entry) == type(""):
            inner = entry
        elif type(entry) == type({}):
            inner = entry.get("command") or ""
            forward = entry.get("forwardAllArgs", forward)
        if inner:
            out.append(inner + (" " + args if args and forward else ""))
    return out

# Node turns the scalars in `env` into strings when it starts a command.
def _nx_command_env(options):
    env = {}
    for name, value in (options.get("env") or {}).items():
        if type(value) == "float":
            value = str(int(value) if value == int(value) else value)
        elif value == None or type(value) in ["bool", "int"]:
            value = _json_encode(value)
        env[name] = value
    return env

def _nx_run_commands_attrs(task_config):
    options = task_config.get("options") or {}
    commands = _nx_run_commands_from_options(options)
    return {
        "commands": commands,
        "cwd": options.get("cwd") or "",
        "env": _nx_command_env(options),
    }

def _nx_workspace_resolver(ctx):
    graph_root = _nx_load_graph(ctx)
    graph = graph_root.get("graph") or graph_root
    nodes = graph.get("nodes") or {}
    resolved_outputs = graph_root.get("resolvedOutputs") or {}
    project_dependencies = _nx_project_dependencies(graph_root)
    graph_file = _nx_attr(ctx, "graph_file", "")
    global_inputs = ["nx.json", "package-lock.json", "pnpm-lock.yaml", "pnpm-workspace.yaml", "yarn.lock", "bun.lock", "bun.lockb", "tsconfig.json", "tsconfig.base.json", "struo.star", "**/package.json", "**/project.json"] + ([graph_file] if graph_file else [])
    project_inputs = {
        project: _nx_workspace_input_patterns(node.get("data") or {}, graph_root.get("namedInputs") or {})
        for project, node in nodes.items()
    }
    task_filter = _nx_attr(ctx, "targets", _NX_DEFAULT_TASKS)
    test_tasks = {name: True for name in _nx_attr(ctx, "test_targets", ["test"])}
    task_filter_set = {}
    for name in task_filter:
        task_filter_set[name] = True
    if task_filter_set:
        task_filter_set.update(test_tasks)

    targets = []
    roots = []
    workspace_outputs = []
    brace_outputs = {}
    executor_graph = ""
    for project_name, node_entry in nodes.items():
        data = node_entry.get("data") or {}
        project_root = data.get("root") or ""
        node_type = node_entry.get("type") or ""
        project_outputs = resolved_outputs.get(project_name) or {}
        for task_name, task_config in (data.get("targets") or {}).items():
            deps = _nx_dependencies_for_target(project_name, task_name, data, project_dependencies, nodes)
            options = dict(task_config.get("options") or {})
            options.update((task_config.get("configurations") or {}).get(task_config.get("defaultConfiguration")) or {})
            entries = project_outputs.get(task_name)
            if entries == None:
                entries = [{"template": output} for output in task_config.get("outputs") or []]
            outputs = []
            for entry in entries:
                if type(entry) == type(""):
                    outputs.append(entry)
                    continue
                template = entry["template"]
                if graph_file and "??" in template and any([
                    "??" in body and body.split("??")[0].strip().split(".")[0] in _NX_OUTPUT_TOKEN_NAMES
                    for body in [segment.split("}")[0] for segment in template.split("{")[1:]]
                ]):
                    fail(project_name + ":" + task_name + ": resolve Nx output fallbacks before saving a graph snapshot: " + template)
                expanded = _nx_expand_output(project_root, project_name, template, options)
                if expanded and not any([
                    "," not in token and token.strip().split(".")[0] in _NX_OUTPUT_TOKEN_NAMES + ["workspaceRoot"]
                    for token in [segment.split("}")[0] for segment in expanded.split("{")[1:]]
                ]):
                    outputs.append(expanded)
            if any(["{" in output for output in outputs]):
                brace_outputs[_json_encode(outputs)] = outputs
            else:
                workspace_outputs.extend(outputs)
            srcs = []
            if project_root:
                srcs.append(project_root + "/**/*")
            executor = task_config.get("executor") or ""
            attrs = {
                "project": project_name,
                "task": task_name,
                "project_root": project_root,
                "srcs_exclude": [(project_root + "/" if project_root not in ["", "."] else "") + "**/node_modules/**"],
                "outputs": outputs,
                "executor": executor,
                "project_type": node_type,
                "runnable": False,
                "commands": [],
                "command_cwd": "",
                "command_env": {},
                "executor_graph": "",
                "_affected_srcs": srcs + project_inputs[project_name] + global_inputs,
                "env_inherit": [entry["env"] for entry in task_config.get("inputs") or [] if type(entry) == type({}) and entry.get("env")],
            }
            if _NX_RUN_COMMANDS_EXECUTORS.get(executor):
                run_commands = _nx_run_commands_attrs({"options": options})
                if run_commands["commands"]:
                    attrs["runnable"] = True
                    attrs["commands"] = run_commands["commands"]
                    attrs["command_cwd"] = run_commands["cwd"]
                    attrs["command_env"] = run_commands["env"]
            elif _NX_RUN_SCRIPT_EXECUTORS.get(executor):
                run_command = (task_config.get("metadata") or {}).get("runCommand") or ""
                if run_command:
                    attrs["runnable"] = True
                    attrs["commands"] = [run_command]
                    attrs["command_cwd"] = project_root
                    attrs["command_env"] = _nx_command_env(task_config.get("options") or {})
            elif executor:
                # Encode once: every plugin task shares the same string.
                executor_graph = executor_graph or _json_encode(graph)
                attrs["runnable"] = True
                attrs["executor_graph"] = executor_graph
            is_test = test_tasks.get(task_name, False)
            if is_test and _nx_attr(ctx, "coverage_per_test", False):
                attrs["coverage_per_test"] = True
                attrs["coverage_sources"] = _nx_attr(ctx, "coverage_sources", [])
            targets.append({
                "name": _nx_task_name(project_name, task_name),
                "kind": "nx_test" if is_test else "nx_task",
                "deps": deps,
                "srcs": srcs,
                "attrs": attrs,
            })
            if task_name == "build" and (node_type == "app" or node_type == "e2e"):
                roots.append(_nx_task_name(project_name, task_name))

    workspace_outputs = sorted(_unique(workspace_outputs))
    by_name = {target["name"]: target for target in targets}
    for target in targets:
        target["attrs"]["workspace_outputs"] = workspace_outputs
        if brace_outputs:
            target["attrs"]["_brace_output_groups"] = [brace_outputs[key] for key in sorted(brace_outputs.keys())]
        target["deps"] = [dependency for dependency in target["deps"] if dependency.removeprefix("./") in by_name]
    if task_filter_set:
        selected = {target["name"]: True for target in targets if task_filter_set.get(target["attrs"]["task"])}
        pending = selected.keys()
        for _ in range(len(targets)):
            if not pending:
                break
            dependencies = []
            for name in pending:
                for dependency in by_name[name]["deps"]:
                    dependency_name = dependency.removeprefix("./")
                    if dependency_name in by_name and dependency_name not in selected:
                        selected[dependency_name] = True
                        dependencies.append(dependency_name)
            pending = dependencies
        targets = [target for target in targets if target["name"] in selected]
        roots = [name for name in roots if name in selected]

    # Like `nx affected`, a change to a project affects every project that
    # depends on it. Each task names one task of each direct upstream project,
    # and test selection follows those names transitively. A project rooted at
    # the workspace root owns every path, so naming it would select its
    # dependents for any change; Nx assigns a file to the project with the
    # deepest root instead. The walk passes through it to its own upstreams.
    emitted = {}
    for target in targets:
        project = target["attrs"]["project"]
        if project not in emitted or target["name"] < emitted[project]:
            emitted[project] = target["name"]
    affected_deps = {}
    for target in targets:
        project = target["attrs"]["project"]
        if project not in affected_deps:
            affected_deps[project] = _nx_affected_deps(project, nodes, project_dependencies, emitted, project_inputs)
        dependencies, inherited_inputs = affected_deps[project]
        target["attrs"]["_affected_deps"] = dependencies
        target["attrs"]["_affected_srcs"] = _unique(target["attrs"]["_affected_srcs"] + inherited_inputs)

    return {
        "targets": targets,
        "roots": _unique(roots),
        "attrs": {
            "_affected_srcs": ["**/*"] if "namedInputs" in graph_root else [],
            "_default_test_roots": [target["name"] for target in targets if target["kind"] == "nx_test"],
        },
    }

def _nx_workspace_impl(ctx):
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "nx_workspace",
        "nx_workspace": True,
        "targets": ctx["deps"],
    }

def _nx_shell_argv(commands):
    joined = ""
    for index in range(len(commands)):
        if index > 0:
            joined += " && "
        joined += "( " + commands[index] + " )"
    if host_os() == "windows":
        return [host_which("cmd.exe"), "/d", "/s", "/c", joined]
    return [host_which("sh"), "-c", joined]

_NX_SNAPSHOT_OUTPUTS = """
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const root = process.cwd();
async function main() {
let status = 1;
const started = performance.now();
try {
  if (spec.graph) {
    let devkit;
    try { devkit = require.resolve('@nx/devkit'); }
    catch (error) { if (error.code !== 'MODULE_NOT_FOUND') throw error; }
    const { runExecutor, readJsonFile } = devkit ? require(devkit) : {
      ...require('nx/src/command-line/run/run'),
      ...require('nx/src/utils/fileutils'),
    };
    const graph = JSON.parse(fs.readFileSync(spec.graph, 'utf8'));
    const projects = Object.fromEntries(Object.entries(graph.nodes).map(([name, node]) => [name, node.data]));
    const context = {
      root, cwd: root, projectGraph: graph,
      projectsConfigurations: { version: 2, projects },
      nxJsonConfiguration: readJsonFile('nx.json'),
      isVerbose: false,
    };
    // Like Nx's getLastValueFromAsyncIterableIterator: the final value counts,
    // including one an executor returns rather than yields, as ng-packagr does.
    const iterator = (await runExecutor({ project: spec.project, target: spec.task }, {}, context))[Symbol.asyncIterator]();
    let previous;
    let current;
    do {
      previous = current;
      current = await iterator.next();
    } while (!current.done);
    const last = current.value !== undefined || !previous ? current.value : previous.value;
    status = last?.success === true ? 0 : 1;
  } else {
    const result = spawnSync(spec.argv[0], spec.argv.slice(1), { cwd: spec.cwd, stdio: 'inherit' });
    if (result.error) throw result.error;
    if (result.signal) process.kill(process.pid, result.signal);
    status = result.status ?? 1;
  }
} catch (error) {
  console.error(error);
}
if (spec.results) {
  const state = status === 0 ? 'passed' : 'failed';
  fs.writeFileSync(spec.results, JSON.stringify({
    schema: 'struo.test_results.v1', target: spec.target,
    runner: { type: 'nx', metadata: { unit: 'suite' } }, status: state,
    summary: { total: 1, passed: status === 0 ? 1 : 0, failed: status === 0 ? 0 : 1, skipped: 0, flaky: 0 },
    cases: [{ id: spec.target + '::suite', name: spec.project + ':' + spec.task, suite: spec.target,
      status: state, attempts: [{ status: state, duration_ms: Math.round(performance.now() - started) }],
      runner_metadata: { unit: 'suite' } }],
    artifacts: { logs: [spec.log], native_results: [] },
  }));
}
if (status !== 0) { process.exitCode = status; return; }
if (!spec.snapshot) return;
const patterns = spec.outputs;
const expanded = patterns.some(p => /[*?{}[\\]!]/.test(p))
  ? require('nx/src/native').expandOutputs(root, patterns)
  : patterns.filter(p => fs.existsSync(p));
const entries = [];
for (const output of [...new Set(expanded)].sort()) {
  const source = path.resolve(output);
  const relative = path.relative(root, source);
  if (!relative || relative === '..' || relative.startsWith('..' + path.sep) || path.isAbsolute(relative)
      || relative.split(path.sep)[0] === '.struo') {
    throw new Error('Nx output must be a scoped workspace path: ' + output);
  }
  const index = entries.length;
  const kind = fs.lstatSync(source).isDirectory() ? 'tree' : 'file';
  fs.mkdirSync(path.join(spec.snapshot, 'files'), { recursive: true });
  fs.cpSync(source, path.join(spec.snapshot, 'files', String(index)), { recursive: true, verbatimSymlinks: true });
  entries.push({ path: relative.split(path.sep).join('/'), kind });
}
fs.mkdirSync(spec.snapshot, { recursive: true });
fs.writeFileSync(path.join(spec.snapshot, 'manifest.json'), JSON.stringify(entries));
}
main().catch(error => { console.error(error); process.exitCode = 1; });
"""

def nx_restore_outputs(ctx):
    snapshot = ctx["args"]["snapshot"]
    entries = json_decode(host_file_read(workspace_root() + "/" + snapshot + "/manifest.json"))
    for index in range(len(entries)):
        entry = entries[index]
        source = snapshot + "/files/" + str(index)
        copy_path(
            source,
            entry["path"],
            kind = entry["kind"],
            inputs = [source],
            identifier = "nx-restore-" + str(index),
        )

# Install records and tool caches that package managers and tools write
# directly inside node_modules. Other dot entries can hold package contents,
# such as Bun's `.bun` and Deno's `.deno` stores or Prisma's generated
# `.prisma` client, so they stay inputs.
_NX_NODE_MODULES_STATE = [
    ".cache", ".vite", ".vitest", ".vitest-cache", ".ignored",
    ".modules.yaml", ".package-lock.json", ".yarn-state.yml", ".yarn-integrity",
]

def _nx_node_modules_state(path):
    parts = path.split("/")
    for index in range(len(parts) - 1):
        if parts[index] == "node_modules":
            entry = parts[index + 1]
            if entry in _NX_NODE_MODULES_STATE or entry.startswith(".pnpm-workspace-state"):
                return True
    return "/node_modules/" in "/" + path and path.endswith(".tsbuildinfo")

def _nx_output_has_pattern(path):
    return any([token in path for token in ["*", "?", "{", "}", "[", "\\", "!"]])

def _nx_source_glob(path):
    if "**" not in path:
        return path
    parts = []
    for component in path.split("/"):
        if "**" in component and component != "**":
            # Nx treats consecutive stars within a path component as one star.
            nonempty = [part for part in component.split("*") if part]
            component = ("*" if component.startswith("*") else "") + "*".join(nonempty) + ("*" if nonempty and component.endswith("*") else "")
        parts.append(component)
    return "/".join(parts)

def _nx_rewritten_inputs(inputs, outputs):
    def patterns(paths):
        globs = [_nx_source_glob(path) for path in paths]
        return globs + [path + "/**/*" for path in globs]

    return _rewritten_task_inputs(
        inputs,
        patterns([output for output in outputs if not output.startswith("!")]),
        patterns([output[1:] for output in outputs if output.startswith("!")]),
    )

def _nx_install_output_excludes(outputs, installs):
    roots = [pattern.removeprefix("./").removesuffix("/**/*") for pattern in installs]
    if any([_nx_output_has_pattern(root) for root in roots]):
        return sorted(outputs)
    return sorted([output for output in outputs if any([
        root == output or root.startswith(output + "/") or output.startswith(root + "/")
        for root in roots
    ])])

_NX_MATCH_BRACE_OUTPUTS = """
const fs = require('node:fs');
const path = require('node:path');
let native;
try { native = require.resolve('nx/src/native'); }
catch (error) {
  if (error.code !== 'MODULE_NOT_FOUND') throw error;
  process.stdout.write('null');
  process.exit(0);
}
const { expandOutputs } = require(native);
const root = process.cwd();
const matches = new Set();
const negated = new Set();
function collect(patterns, into) {
  for (const match of expandOutputs(root, patterns)) {
    const file = path.relative(root, path.resolve(root, match));
    if (!file || file === '..' || file.startsWith('..' + path.sep) || path.isAbsolute(file)) continue;
    const relative = file.split(path.sep).join('/');
    into.add(fs.lstatSync(file).isDirectory() ? relative + '/' : relative);
  }
}
for (const group of JSON.parse(fs.readFileSync(process.env.NX_OUTPUT_GROUPS, 'utf8'))) {
  if (group.some(pattern => !pattern.startsWith('!'))) collect(group, matches);
  const inputs = group.filter(pattern => pattern.startsWith('!')).map(pattern => pattern.slice(1));
  // Nx's negative patterns can veto a match at any directory depth.
  if (inputs.length) collect(inputs.flatMap(pattern => [pattern, '**/' + pattern]), negated);
}
process.stdout.write(JSON.stringify([[...matches].sort(), [...negated].sort()]));
"""

def _nx_match_brace_outputs(node, groups):
    matches = json_decode(host_command(
        [node, "-e", _NX_MATCH_BRACE_OUTPUTS],
        cwd = workspace_root(),
        env = {"NX_OUTPUT_GROUPS": "{{struo.command_files}}/outputs.json"},
        files = {"outputs.json": _json_encode(groups)},
    ))
    if matches == None:
        negated = []
        for group in groups:
            for output in group:
                if not output.startswith("!"):
                    continue
                prefix = []
                for component in output[1:].split("/"):
                    if component in ["", ".", ".."] or _nx_output_has_pattern(component):
                        break
                    prefix.append(component)
                if prefix:
                    subtree = "**/" + "/".join(prefix)
                    negated.extend([subtree, subtree + "/**/*"])
                else:
                    negated.append("**/*")
        return [], _unique(negated)
    return [
        [_glob_literal(path.removesuffix("/")) + ("/**/*" if path.endswith("/") else "") for path in paths]
        for paths in matches
    ]

def _nx_task_impl(ctx, is_test = False):
    project = _nx_attr(ctx, "project", "")
    task = _nx_attr(ctx, "task", "")
    if not project or not task:
        fail(ctx["label"]["id"] + ": nx_task requires `project` and `task` attributes")

    outputs = _nx_attr(ctx, "outputs", [])
    executor = _nx_attr(ctx, "executor", "")
    runnable = _nx_attr(ctx, "runnable", False)
    commands = _nx_attr(ctx, "commands", [])
    executor_graph = _nx_attr(ctx, "executor_graph", "")

    provider = {
        "label_id": ctx["label"]["id"],
        "target_kind": "nx_test" if is_test else "nx_task",
        "nx_project": project,
        "nx_task_name": task,
        "executor": executor,
        "runnable": runnable,
        "outputs": outputs,
    }
    if ctx["verb"] != "build" and not is_test:
        return provider

    if not runnable or (not commands and not executor_graph):
        fail(ctx["label"]["id"] + ": nx executor `" + executor + "` has no resolved commands or executor graph")

    all_outputs = _nx_attr(ctx, "workspace_outputs", [])
    brace_groups = _nx_attr(ctx, "_brace_output_groups", [])
    if not brace_groups:
        all_outputs = all_outputs or outputs
        if any(["{" in output for output in all_outputs]):
            brace_groups = [all_outputs]
            all_outputs = []
    # A negative-only list must never snapshot the rest of the workspace.
    if all([output.startswith("!") for output in outputs]):
        outputs = []
    node = _nx_node(ctx)
    generated = [_nx_source_glob(output) for output in all_outputs if not output.startswith("!")]
    output_patterns = generated + [output + "/**/*" for output in generated]
    negated = []
    if brace_groups:
        captured, negated = _nx_match_brace_outputs(node, brace_groups)
        output_patterns += captured
    cwd = _nx_attr(ctx, "command_cwd", "") or "."
    install_patterns = _nx_attr(ctx, "dependencies", ["node_modules/**/*"])
    for directory in [_nx_attr(ctx, "project_root", ""), cwd]:
        parts = [part for part in directory.split("/") if part and part != "."]
        if not directory.startswith("/") and ".." not in parts:
            install_patterns = install_patterns + ["/".join(parts[:end]) + "/node_modules/**/*" for end in range(1, len(parts) + 1)]
    dependency_outputs = _unique([path for dep in ctx["deps"] for path in dep.get("nx_artifact_outputs", [])])
    # Nx's native glob walker can skip install trees. Only unambiguously
    # captured paths may replace files in the installed inputs.
    captured_outputs = [] if any([_nx_output_has_pattern(output) for output in outputs]) else outputs
    artifact_outputs = _unique(dependency_outputs + captured_outputs)
    install_excludes = _nx_install_output_excludes(artifact_outputs, install_patterns)
    inputs = _unique(
        # Nx's file map skips what `.nxignore` and `.gitignore` exclude, such
        # as fixtures a test writes into the source tree, and `.nxignore`
        # rules win over `.gitignore` ones at every level.
        glob(
            ["**/*"],
            exclude = output_patterns + ["node_modules/**/*", ".git/**/*", ".nx/**/*", ".struo/**/*", "dist/**/*", "tmp/**/*"],
            ignore_files = [".nxignore", ".gitignore"],
        ) +
        _file_globs([_nx_source_glob(output[1:]) for output in all_outputs if output.startswith("!")]) +
        _file_globs(negated, exclude = output_patterns + [".git/**/*", ".nx/**/*", ".struo/**/*"]) +
        _file_globs(_nx_attr(ctx, "config", ["nx.json", "package.json", "pnpm-lock.yaml", "yarn.lock", "package-lock.json"])) +
        _file_globs(
            _unique(install_patterns),
            exclude = install_excludes + [output + "/**/*" for output in install_excludes],
        ),
    )
    # Nx identifies installed packages by their lockfile version, so state
    # that package managers and tools write into node_modules never reaches
    # its hashes: Vite's prebundles, Vitest's typecheck build info, and pnpm's
    # install records, which hold the checkout path and install time.
    inputs = [path for path in inputs if not _nx_node_modules_state(path)]
    dependency_artifacts = _unique([path for dep in ctx["deps"] for path in dep.get("artifact_inputs", [])])
    inputs = _unique(inputs + dependency_artifacts)

    env = _nx_env_with_path(_nx_env(), node, cwd)
    for name in _nx_attr(ctx, "env_inherit", []):
        value = host_env(name)
        if value:
            env[name] = value
    for name, value in _nx_attr(ctx, "command_env", {}).items():
        env[name] = value
    for name, value in _nx_attr(ctx, "env", {}).items():
        env[name] = value

    if is_test and _nx_attr(ctx, "coverage_per_test", False):
        if executor_graph or len(commands) != 1 or outputs:
            fail("Nx coverage requires one native Jest or Vitest command without plugin execution or task outputs")
        provider.update(_javascript_task_coverage(ctx, commands[0], cwd, inputs, env, "nx_test"))
        provider["artifact_inputs"] = dependency_artifacts
        provider["nx_artifact_outputs"] = dependency_outputs
        return provider

    node_version = host_command([node, "--version"]).strip()

    argv = _nx_shell_argv(commands) if commands else []
    action_outputs = outputs
    snapshot = None
    if outputs:
        snapshot = declare_output("nx-outputs")
        action_outputs = [snapshot]
    provider["artifact_inputs"] = dependency_artifacts + ([snapshot] if snapshot else [])
    provider["nx_artifact_outputs"] = artifact_outputs
    # A file rather than `node -e`: workers forked with a copy of
    # `process.execArgv`, such as jest-worker's, would rerun an `-e` script.
    runner = declare_output("nx-run.cjs")
    spec = {
        "argv": argv, "cwd": cwd, "outputs": outputs, "snapshot": snapshot,
        "graph": declare_output("nx-graph.json") if executor_graph else "", "project": project, "task": task,
    }
    argv = [node, runner]
    log = ""
    test_dir = None
    if is_test:
        test_dir = _test_output_dir(ctx)
        results = test_dir + "/test_results.json"
        log = test_dir + "/nx.log"
        spec.update({"results": results, "log": log, "target": ctx["label"]["id"]})
        action_outputs = action_outputs + [results, log]
        # No `affected_inputs`: these are every workspace file the task hashes,
        # so each would select every Nx test. Like `nx affected`, test
        # selection follows project ownership and `_affected_deps` instead.
        provider["test_discovery_inputs"] = inputs
        provider["test_info"] = {
            "schema": "struo.test_info.v1", "target": ctx["label"]["id"],
            "runner": {"type": "nx", "display_name": "Nx", "metadata": {"unit": "suite"}},
            "command": {"argv": argv, "env": env, "cwd": "."},
            "outputs": {"results": results, "logs": [log], "native_results": [], "coverage": []},
            "listing": {"supported": False, "strategy": "unsupported"},
            "filtering": {"case_filtering": "unsupported"},
            "sharding": {"supported": False, "granularity": "target"},
            "retries": {"supported": False, "default_attempts": 1},
            "execution": {"cacheable": True, "run_from_workspace_root": True},
            "labels": [], "metadata": {},
        }
        if ctx["verb"] not in ["build", "test"]:
            return provider
    write_path(runner, "const spec = JSON.parse(" + _json_encode(_json_encode(spec)) + ");\n" + _NX_SNAPSHOT_OUTPUTS)
    inputs = inputs + [runner]
    if executor_graph:
        write_path(spec["graph"], executor_graph)
        inputs = inputs + [spec["graph"]]
    redirects = {"stdout": log, "stderr": log} if log else {}

    run_action(
        display_name = "Run Nx task · " + project + ":" + task,
        presentation = _action_metadata(context = [_action_context("nx.task", project + ":" + task)]),
        source_files = _action_source_files(inputs),
        argv = argv,
        inputs = inputs,
        rewritten_inputs = _nx_rewritten_inputs(inputs, outputs),
        outputs = action_outputs,
        clean_paths = ([snapshot] if snapshot else []) + ([results, log] if test_dir else []),
        create_dirs = [test_dir] if test_dir else [],
        env = env,
        cwd = ".",
        toolchain_identity = "struo.nx.task.v3\x00" + executor + "\x00" + node + "\x00" + node_version,
        identifier = ctx["label"]["id"] + ":nx-run-commands",
        **redirects
    )
    if snapshot:
        expand_actions(
            implementation = "nx_restore_outputs",
            inputs = [snapshot + "/manifest.json"],
            outputs = [],
            args = {"snapshot": snapshot},
        )
    return provider

def _nx_test_impl(ctx):
    if ctx["verb"] == "affected-inputs" and not _nx_attr(ctx, "coverage_per_test", False):
        return {}
    return _nx_task_impl(ctx, is_test = True)

nx_workspace = target_kind(
    docs = "Native Nx workspace seed. Its resolver loads the full Nx project graph, including external packages, translates every project and task into a first-class Struo target, and hands scheduling, caching, and remote execution to Struo instead of `nx run`.",
    attrs = [
        attr("node", "string", default = "\"node\"", docs = "Node.js executable name, absolute path, or workspace-relative path.", configurable = False),
        attr("targets", "list<string>", default = "[\"build\", \"test\", \"lint\"]", docs = "Nx task names to emit, together with their transitive task dependencies. Defaults to build, test, and lint. Set an empty list to include every task in the graph.", configurable = False),
        attr("test_targets", "list<string>", default = "[\"test\"]", docs = "Nx task names that run test suites, such as `test:lib`. They are emitted as `nx_test` targets, even when `targets` leaves them out, so `struo test` and `struo query affected-tests` select them. Setting it replaces the default; include `test` to keep tasks named `test` as suites.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative text globs supplied to native integration resolution. Defaults to srcs when empty.", configurable = False),
        attr("graph_file", "string", default = "\"\"", docs = "Optional workspace-relative path to a checked-in Nx project-graph JSON snapshot. Include external package nodes for plugin execution. Struo reads it directly instead of invoking Nx, allowing graph inspection without Node.js or node_modules/nx.", configurable = False),
        attr("coverage_per_test", "bool", default = "false", docs = "Forward isolated coverage opt-in to generated native Jest or Vitest test command targets.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Product source globs forwarded to generated coverage-enabled test targets.", configurable = False),
        attr("_affected_srcs", "list<string>", default = "[]", docs = "Resolver-owned catch-all that prevents files no Nx project reads from selecting this workspace's tests.", configurable = False),
        attr("_default_test_roots", "list<string>", default = "[]", docs = "Resolver-owned first-party test target names, including library suites, for targetless test selection.", configurable = False),
    ],
    resolver = _nx_workspace_resolver,
    deps = [dep("deps", ["nx_task", "nx_test"], "Nx tasks emitted by native integration discovery.")],
    providers = ["nx_workspace"],
    verbs = [verb("build", [])],
    tools = [_NX_NODE_TOOL, _NX_TOOL],
    examples = [
        example(
            "nx-workspace-native-project",
            name = "Nx native integration seed",
            use_when = "Use this when an Nx workspace should derive first-party build, test, and lint targets from nx.json without redeclaring them in Struo.",
        ),
    ],
    impl = _nx_workspace_impl,
)

def _nx_task_inventory(ctx):
    if ctx["attr"].get("dependencies", ["node_modules/**/*"]) != ["node_modules/**/*"]:
        return _dependency_inventory_partial(ctx, "javascript-installed.v1")
    directories = [""]
    for directory in [ctx["attr"].get("project_root", ""), ctx["attr"].get("command_cwd", "")]:
        parts = directory.split("/")
        directories.extend(["/".join(parts[:end]) for end in range(1, len(parts) + 1)])
    return _javascript_installed_inventory(ctx, _unique(directories))

def _nx_task_attrs():
    return _DEPENDENCY_INVENTORY_ATTRS + [
        attr("project", "string", required = True, docs = "Nx project name as it appears in the project graph.", configurable = False),
        attr("task", "string", required = True, docs = "Nx target name for this project, such as `build`, `test`, or `lint`.", configurable = False),
        attr("project_root", "string", default = "\"\"", docs = "Workspace-relative directory that holds the project's sources.", configurable = False),
        attr("srcs_exclude", "list<string>", default = "[]", docs = "Resolver-owned globs that exclude installed packages from the project's declared sources. Execution still tracks installed dependencies separately.", configurable = False),
        attr("outputs", "list<string>", default = "[]", docs = "Workspace-relative Nx output paths or patterns with `{projectRoot}`, `{workspaceRoot}`, and `{projectName}` expanded. Only existing matches are cached; absent outputs are valid.", configurable = False),
        attr("executor", "string", default = "\"\"", docs = "Nx executor id, kept for provenance so cache keys segregate between executors.", configurable = False),
        attr("executor_graph", "string", default = "\"\"", docs = "Resolver-owned canonical project graph used to invoke a plugin executor directly, without Nx scheduling or caching.", configurable = False),
        attr("workspace_outputs", "list<string>", default = "[]", docs = "Resolver-owned workspace output patterns excluded from source hashing.", configurable = False),
        attr("_brace_output_groups", "list<list<string>>", default = "[]", docs = "Resolver-owned output lists that need Nx's native matcher to interpret braces and negations together.", configurable = False),
        attr("project_type", "string", default = "\"\"", docs = "Nx project type reported by the graph: `app`, `lib`, or `e2e`.", configurable = False),
        attr("runnable", "bool", default = "false", docs = "True when the resolver supplied commands or a plugin executor graph.", configurable = False),
        attr("commands", "list<string>", default = "[]", docs = "Resolver-owned shell commands lowered from the Nx `run-commands` executor options.", configurable = False),
        attr("command_cwd", "string", default = "\"\"", docs = "Workspace-relative working directory for the lowered command, mirroring the executor's `cwd` option.", configurable = False),
        attr("command_env", "map<string, string>", default = "{}", docs = "Environment variables from the executor's `env` option applied before user-supplied `env`.", configurable = False),
        attr("node", "string", default = "\"node\"", docs = "Node.js executable used to identify the toolchain in the cache key.", configurable = False),
        attr("dependencies", "list<string>", default = "[\"node_modules/**/*\"]", docs = "Installed package files required at execution time.", configurable = False),
        attr("config", "list<string>", default = "[\"nx.json\", \"package.json\", \"pnpm-lock.yaml\", \"yarn.lock\", \"package-lock.json\"]", docs = "Workspace-level configuration inputs.", configurable = False),
        attr("env", "map<string, string>", default = "{}", docs = "User-supplied environment variables applied last.", configurable = True),
        attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variables inherited by name.", configurable = False),
        attr("_affected_srcs", "list<string>", docs = "Resolver-owned project sources and workspace file patterns named by Nx task inputs for affected test selection.", configurable = False),
        attr("_affected_deps", "list<string>", default = "[]", docs = "Resolver-owned names of one task per upstream Nx project. `struo query affected-tests` selects this target's tests when one of those targets' inputs changes, as `nx affected` does. Builds do not wait for them.", configurable = False),
    ]

nx_task = target_kind(
    docs = "One Nx task. Struo schedules and caches resolved commands or invokes a plugin through Nx's executor API without Nx scheduling or caching.",
    attrs = _nx_task_attrs(),
    resolver = _nx_task_inventory,
    resolver_metadata_only = True,
    deps = [dep("deps", ["nx_task"], "Upstream Nx tasks whose outputs this task depends on.")],
    providers = ["nx_task"],
    verbs = [verb("build", [])],
    tools = [_NX_NODE_TOOL, _NX_TOOL],
    examples = [
        example(
            "nx-task",
            name = "Nx task",
            use_when = "Use this to schedule one Nx task through Struo when the workspace is not fully covered by the `nx` native project.",
        ),
    ],
    impl = _nx_task_impl,
)

nx_test = target_kind(
    docs = "One Nx test task, executed as a cacheable target-level suite with normalized results and logs. Uses the same resolved commands and plugin executor API as nx_task.",
    resolver = _nx_task_inventory,
    resolver_metadata_only = True,
    attrs = _nx_task_attrs() + [
        attr("coverage_per_test", "bool", default = "false", docs = "Discover and isolate native cases for a single Jest or Vitest command task.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Product JavaScript or TypeScript source globs to instrument.", configurable = False),
    ],
    deps = [dep("deps", ["nx_task"], "Prerequisite Nx tasks built before the test suite.")],
    providers = ["nx_task", "struo_test_info"],
    verbs = [verb("build", []), verb("test", ["default", "test_results", "logs"]), verb("test-discovery", ["test_inventory"]), verb("affected-inputs", [])],
    tools = [_NX_NODE_TOOL, _NX_TOOL],
    examples = [example("nx-test", name = "Nx test suite", use_when = "Run one Nx test command as a cacheable suite with normalized results.")],
    impl = _nx_test_impl,
)

nx = native_project(
    target_kind = "nx_workspace",
    docs = "Recognizes a native Nx workspace from nx.json and emits `nx_task` targets for each project's build, test, and lint tasks.",
    markers = ["nx.json"],
    target_name = "nx",
    inputs = ["package.json", "pnpm-lock.yaml", "pnpm-workspace.yaml", "yarn.lock", "package-lock.json", "**/project.json", "**/package.json"],
    manifests = ["nx.json", "pnpm-lock.yaml", "pnpm-workspace.yaml", "yarn.lock", "package-lock.json", "**/project.json", "**/package.json", "**/tsconfig*.json"],
    exclude = _native_project_generated_dirs() + ["node_modules", "dist", ".nx", "tmp"],
    input_exclude = ["node_modules", ".nx", ".git", "dist", "tmp"],
    on_match = "stop",
    requires_tools = ["node"],
)
