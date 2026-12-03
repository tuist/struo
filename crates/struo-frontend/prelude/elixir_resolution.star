def _mix_numeric(text):
    if not text or len(text) > 14 or (len(text) > 1 and text.startswith("0")):
        fail("Invalid Mix version component: " + text)
    for character in text.elems():
        if character not in "0123456789":
            fail("Invalid Mix version component: " + text)
    return int(text)

def _mix_version(text, approximate = False):
    build = text.split("+", 1)
    parts = build[0].split("-", 1)
    numbers = parts[0].split(".")
    if len(numbers) not in ([2, 3] if approximate else [3]):
        fail("Invalid Mix version: " + text)
    core = [_mix_numeric(number) for number in numbers]
    pre = []
    for identifiers in parts[1:] + build[1:]:
        for identifier in identifiers.split("."):
            if not identifier:
                fail("Invalid Mix version: " + text)
            for character in identifier.elems():
                if character not in "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ-":
                    fail("Invalid Mix version: " + text)
    if len(parts) == 2:
        for identifier in parts[1].split("."):
            numeric = all([c in "0123456789" for c in identifier.elems()])
            pre.append((0, _mix_numeric(identifier)) if numeric else (1, identifier))
    return (core[0], core[1], core[2] if len(core) == 3 else 0, 1 if not pre else 0, pre, len(core))

def _mix_version_order(text):
    return (_mix_version(text)[:5], text)

def _mix_match_comparator(version, comparator):
    comparator = comparator.strip(" ")
    operator = "=="
    for candidate in ["~>", ">=", "<=", "==", "!=", ">", "<", "!"]:
        if comparator.startswith(candidate):
            operator = candidate
            comparator = comparator[len(candidate):].strip(" ")
            break
    required = _mix_version(comparator, approximate = operator == "~>")
    left = version[:5]
    right = required[:5]
    if operator == "==":
        return left == right
    if operator in ["!=", "!"]:
        return left != right
    if operator == "<":
        return left < right
    if operator == "<=":
        return left <= right
    admits_pre = version[3] == 1 or required[3] == 0
    if operator == ">":
        return left > right and admits_pre
    if operator == ">=":
        return left >= right and admits_pre
    upper = (required[0] + 1, 0, 0) if required[5] == 2 else (required[0], required[1] + 1, 0)
    return left >= right and version[:3] < upper and admits_pre

def mix_version_matches(version, requirement):
    parsed = _mix_version(version)
    if requirement == None:
        return True
    requirement = requirement.strip(" ")
    matches = []
    for alternative in requirement.split(" or "):
        matches.append(all([_mix_match_comparator(parsed, item) for item in alternative.split(" and ")]))
    return any(matches)

def _mix_hex_identity(dependency):
    for option in ["git", "github", "path", "in_umbrella"]:
        if option in dependency and dependency[option] not in [None, False]:
            fail("mix_resolve requires Hex declarations; Git and path manifests must be evaluated before selecting this Hex dependency set")
    for option in ["hex", "repo", "organization"]:
        if option in dependency and (type(dependency[option]) != type("") or not dependency[option]):
            fail("Invalid explicit Hex source option: " + option)
    repo = "hexpm:" + dependency["organization"] if dependency.get("organization") else dependency.get("repo") or "hexpm"
    return repo + "/" + (dependency.get("hex") or dependency["app"])

def _mix_dependency_identity(dependency):
    return dependency.get("_mix_source_key") or _mix_hex_identity(dependency)

def _mix_hex_lock_release(entry):
    if len(entry) < 6 or entry[0] != "hex" or type(entry[5]) != type([]):
        fail("Mix Hex lock entry must include its child declarations")
    dependencies = []
    for child in entry[5]:
        options = {item[0]: item[1] for item in reversed(child[2])}
        dependencies.append(dict(options, app = child[0], requirement = child[1]))
    return {
        "dependencies": dependencies,
        "checksum": entry[3],
        "managers": entry[4],
        "outer_checksum": entry[7] if len(entry) > 7 else None,
    }

def _mix_hex_lock_entry(declaration, version, release):
    children = []
    for child in sorted(release["dependencies"], key = _mix_dependency_order):
        children.append([child["app"], child.get("requirement"), [
            ["hex", child.get("hex") or child["app"]],
            ["repo", _mix_hex_identity(child).rsplit("/", 1)[0]],
            ["optional", child.get("optional", False)],
        ]])
    return ["hex", declaration.get("hex") or declaration["app"], version,
            release["checksum"], release.get("managers"), children,
            _mix_hex_identity(declaration).rsplit("/", 1)[0], release.get("outer_checksum")]

def _mix_dependency_order(dependency):
    return (dependency["app"], _mix_dependency_identity(dependency), dependency.get("requirement") or "")

def _mix_compilation_options(declaration):
    return [(key in declaration, declaration.get(key)) for key in ["_mix_app", "compile", "manager"]] + [declaration.get("env", "prod"), declaration.get("system_env", [])]

def _mix_source_context(declaration):
    return {"env": declaration.get("env", "prod"), "system_env": declaration.get("system_env", []), "manager": declaration.get("manager") or declaration.get("_mix_parent_manager")}

def _mix_selection_constraints(roots, selected):
    declarations = sorted(roots, key = _mix_dependency_order)
    overrides = {}
    for root in declarations:
        if root.get("override"):
            if root["app"] in overrides and overrides[root["app"]] != root:
                return {"error": "Conflicting root overrides for " + root["app"]}
            overrides[root["app"]] = root
    required = {}
    optional = []
    expanded = {}
    for index in range(4096):
        if index >= len(declarations):
            break
        dependency = declarations[index]
        app = dependency["app"]
        if dependency.get("optional") and index >= len(roots):
            optional.append(dependency)
            continue
        required.setdefault(app, []).append(dependency)
        if app not in expanded and app in selected:
            expanded[app] = True
            declarations.extend(selected[app]["release"]["dependencies"])
    if len(declarations) > 4096:
        return {"error": "Mix dependency declaration limit exceeded", "limit": True}
    packages = {}
    for app in sorted(required):
        active = overrides.get(app) or required[app][0]
        identity = _mix_dependency_identity(active)
        if identity in packages and packages[identity] != app:
            return {"error": "Conflicting Mix aliases " + packages[identity] + " and " + app + " for " + identity}
        packages[identity] = app
        if app not in overrides:
            for declaration in required[app]:
                if _mix_dependency_identity(declaration) != identity:
                    return {"error": "Conflicting Mix source declarations for " + app}
                if _mix_compilation_options(declaration) != _mix_compilation_options(active):
                    return {"error": "Conflicting Mix compilation options for " + app}
    for declaration in optional:
        identity = _mix_dependency_identity(declaration)
        if identity in packages:
            app = packages[identity]
            if app != declaration["app"]:
                return {"error": "Conflicting Mix aliases " + app + " and " + declaration["app"] + " for " + identity}
        app = declaration["app"]
        if app in required and app not in overrides:
            if _mix_dependency_identity(required[app][0]) != identity:
                return {"error": "Conflicting optional Mix source declarations for " + app}
            if _mix_compilation_options(declaration) != _mix_compilation_options(required[app][0]):
                return {"error": "Conflicting optional Mix compilation options for " + app}
            required[app].append(declaration)
    return {
        "required": {app: [overrides[app]] if app in overrides else required[app] for app in sorted(required)},
        "packages": packages,
    }

def _mix_candidate_matches(candidate, requirements):
    return candidate["identity"] == _mix_dependency_identity(requirements[0]) and all([
        mix_version_matches(candidate["version"], item.get("requirement")) for item in requirements
    ])

def _mix_candidates(app, requirements, metadata, lock, sources):
    identity = _mix_dependency_identity(requirements[0])
    if requirements[0].get("_mix_source_key"):
        source = sources.get(identity)
        if source == None or (source.get("evaluation") != None and source["evaluation"] != _mix_source_context(requirements[0])):
            return {"source_request": identity, "declaration": requirements[0]}
        if source["app"] != app:
            return {"error": "Mix source manifest declares " + source["app"] + " instead of " + app}
        candidate = {"identity": identity, "version": source["version"], "release": source, "source": True}
        return {"candidates": [candidate] if _mix_candidate_matches(candidate, requirements) else []}
    versions = metadata.get(identity)
    prior = lock.get(app)
    pinned = None
    if prior and prior[0] == "hex":
        prior_identity = (prior[6] if len(prior) > 6 and prior[6] else "hexpm") + "/" + prior[1]
        if prior_identity == identity:
            pinned = {"identity": identity, "version": prior[2], "release": _mix_hex_lock_release(prior)}
            if not _mix_candidate_matches(pinned, requirements):
                pinned = None
    if versions == None and (pinned == None or not pinned["release"].get("outer_checksum")):
        return {"request": identity}
    candidates = []
    if pinned != None:
        observed = (versions or {}).get(pinned["version"])
        if observed != None:
            for checksum in ["checksum", "outer_checksum"]:
                expected = pinned["release"].get(checksum)
                if expected and observed.get(checksum) != expected:
                    return {"error": "Hex metadata changed the locked " + checksum + " for " + identity + " " + pinned["version"]}
            locked_children = _mix_hex_lock_entry(requirements[0], pinned["version"], pinned["release"])[5]
            observed_children = _mix_hex_lock_entry(requirements[0], pinned["version"], observed)[5]
            if locked_children != observed_children:
                return {"error": "Hex metadata disagrees with locked child declarations for " + identity + " " + pinned["version"]}
            if not pinned["release"].get("outer_checksum"):
                if not observed.get("outer_checksum"):
                    return {"error": "Authenticated Hex metadata is missing its outer checksum for " + identity}
                pinned["release"] = dict(pinned["release"], outer_checksum = observed["outer_checksum"])
        if pinned["release"].get("outer_checksum"):
            candidates.append(pinned)
    for version in sorted(versions or {}, key = _mix_version_order, reverse = True):
        release = versions[version]
        candidate = {"identity": identity, "version": version, "release": release}
        if pinned != None and version == pinned["version"]:
            continue
        if _mix_candidate_matches(candidate, requirements):
            if release.get("dependencies") == None or not release.get("checksum") or not release.get("outer_checksum"):
                return {"error": "Incomplete authenticated Hex release metadata for " + identity + " " + version}
            if any([not child.get("requirement") for child in release["dependencies"]]):
                return {"error": "Hex release child metadata is missing its requirement for " + identity + " " + version}
            candidates.append(candidate)
    return {"candidates": candidates}

def _mix_declaration_active(declaration, env, target):
    for key, value in [("only", env), ("targets", target)]:
        selection = declaration.get(key)
        if selection != None:
            selection = selection if type(selection) == type([]) else [selection]
            if value not in selection:
                return False
    return True

def mix_resolve(declarations, metadata, lock = None, lock_text = "", retained_terms = None, mix_env = "prod", mix_target = "host", sources = None):
    declarations = [item for item in declarations if _mix_declaration_active(item, mix_env, mix_target)]
    lock = lock or {}
    pending = [{}]
    alternatives = {}
    conflict = "Mix dependency requirements have no compatible solution"
    for _step in range(10000):
        if not pending:
            if alternatives:
                return {"status": "metadata", "requests": sorted(alternatives)}
            return {"status": "conflict", "message": conflict}
        selected = pending.pop()
        constraints = _mix_selection_constraints(declarations, selected)
        if constraints.get("error"):
            if constraints.get("limit"):
                return {"status": "limit", "message": constraints["error"]}
            conflict = constraints["error"]
            continue
        required = constraints["required"]
        if any([not _mix_candidate_matches(selected[app], required[app]) for app in required if app in selected]):
            continue
        unresolved = [app for app in required if app not in selected]
        if unresolved:
            requests = []
            source_requests = {}
            choices = {}
            for app in unresolved:
                result = _mix_candidates(app, required[app], metadata, lock, sources or {})
                if result.get("error"):
                    return {"status": "conflict", "message": result["error"]}
                if result.get("request"):
                    requests.append(result["request"])
                elif result.get("source_request"):
                    source_requests[result["source_request"]] = result["declaration"]
                else:
                    choices[app] = result["candidates"]
            if source_requests:
                return {"status": "sources", "requests": sorted(source_requests), "source_declarations": source_requests, "metadata_requests": sorted(_unique(requests))}
            if requests:
                return {"status": "metadata", "requests": sorted(_unique(requests))}
            app = unresolved[0]
            if not choices[app]:
                conflict = "Mix dependency " + app + " has incompatible requirements: " + ", ".join([item.get("requirement") or "any" for item in required[app]])
            for candidate in reversed(choices[app]):
                if not candidate.get("source") and candidate["identity"] not in metadata:
                    alternatives[candidate["identity"]] = True
                pending.append(dict(selected, **{app: candidate}))
            if len(pending) > 4096:
                return {"status": "limit", "message": "Mix candidate search frontier limit exceeded"}
            continue
        updated = dict(lock)
        edges = {}
        for app in required:
            choice = selected[app]
            if choice.get("source"):
                if choice["release"].get("lock"):
                    updated[app] = choice["release"]["lock"]
            else:
                entry = _mix_hex_lock_entry(required[app][0], choice["version"], choice["release"])
                prior = lock.get(app)
                updated[app] = prior if prior and prior[0] == "hex" and _mix_hex_lock_release(prior) == choice["release"] and prior[1] == entry[1] and prior[2] == entry[2] and (prior[6] if len(prior) > 6 and prior[6] else "hexpm") == entry[6] else entry
            edges[app] = sorted(_unique([child["app"] for child in choice["release"]["dependencies"] if child["app"] in required]))
        ordered = {}
        for _ in range(len(required)):
            ready = [app for app in required if app not in ordered and all([child in ordered for child in edges[app]])]
            if not ready:
                break
            ordered.update({app: True for app in ready})
        if len(ordered) != len(required):
            conflict = "Mix dependency graph contains a cycle"
            continue
        return {
            "status": "solved",
            "lock": updated,
            "lock_text": mix_encode_lock(updated, previous = lock, previous_text = lock_text, retained_terms = retained_terms),
            "dependencies": edges,
            "declarations": {app: required[app][0] for app in required},
        }
    return {"status": "limit", "message": "Mix candidate search step limit exceeded"}

def _mix_lock_string(value):
    return "\"" + value.replace("\\", "\\\\").replace("\"", "\\\"").replace("\n", "\\n").replace("\r", "\\r").replace("\t", "\\t").replace("\u2028", "\\u2028").replace("\u2029", "\\u2029").replace("#{", "\\#{") + "\""

def _mix_lock_atom(value):
    return ":" + _mix_lock_string(value)

def _mix_lock_options(options):
    result = []
    for key, value in options:
        if type(value) == type(True):
            encoded = "true" if value else "false"
        elif type(value) == type(0):
            encoded = str(value)
        elif value == None:
            encoded = "nil"
        elif key in ["hex", "manager"]:
            encoded = _mix_lock_atom(value)
        elif type(value) == type(""):
            encoded = _mix_lock_string(value)
        else:
            fail("Unsupported native Mix lock option: " + key)
        result.append("{" + _mix_lock_atom(key) + ", " + encoded + "}")
    return "[" + ", ".join(result) + "]"

def _mix_lock_term(entry):
    if entry[0] == "git" and len(entry) == 4:
        return "{:git, " + _mix_lock_string(entry[1]) + ", " + _mix_lock_string(entry[2]) + ", " + _mix_lock_options(entry[3]) + "}"
    if entry[0] != "hex" or len(entry) not in [6, 7, 8]:
        fail("Unsupported Mix lock entry; retain its native term before editing the lock")
    children = []
    for app, requirement, options in entry[5]:
        children.append("{" + _mix_lock_atom(app) + ", " + ("nil" if requirement == None else _mix_lock_string(requirement)) + ", " + _mix_lock_options(options) + "}")
    managers = "nil" if entry[4] == None else "[" + ", ".join([_mix_lock_atom(manager) for manager in entry[4]]) + "]"
    fields = [":hex", _mix_lock_atom(entry[1]), _mix_lock_string(entry[2]), _mix_lock_string(entry[3]), managers, "[" + ", ".join(children) + "]"]
    fields.extend(["nil" if value == None else _mix_lock_string(value) for value in entry[6:]])
    return "{" + ", ".join(fields) + "}"

def mix_encode_lock(lock, previous = None, previous_text = "", retained_terms = None):
    if previous == lock and previous_text:
        return previous_text
    retained_terms = retained_terms or {}
    entries = []
    for app in sorted(lock):
        term = retained_terms.get(app) if previous and previous.get(app) == lock[app] else None
        entries.append("  " + _mix_lock_string(app) + ": " + (term or _mix_lock_term(lock[app])) + ",\n")
    return "%{\n" + "".join(entries) + "}\n"

def _mix_owned_evaluator_source():
    return """
# Native Mix must not be available, including through dynamic apply/3.
native_mix_paths = Enum.filter(:code.get_path(), fn path -> Path.basename(Path.dirname(to_string(path))) == "mix" end)
native_mix_modules = for path <- native_mix_paths, file <- File.ls!(path), String.ends_with?(file, ".beam"), do: Path.rootname(file)
:persistent_term.put(:struo_native_mix_modules, MapSet.new(native_mix_modules))
for path <- native_mix_paths do
  :code.del_path(path)
end
if Code.loaded?(Mix) or Code.loaded?(Mix.Project), do: raise("mix.owned_loader: native Mix was already loaded")

defmodule Mix.Error do
  defexception message: nil, mix: 1
end

defmodule Mix do
  def env, do: :persistent_term.get(:struo_mix_env, :dev)
  def target, do: :persistent_term.get(:struo_mix_target, :host)
  def compilers, do: [:erlang, :elixir, :app]
  def raise(message) when is_binary(message), do: Kernel.raise(Mix.Error, message: message)
end

defmodule Mix.Task do
  @callback run([binary]) :: any
  def supported_attributes, do: [:shortdoc, :recursive, :preferred_cli_env, :requirements]
  defmacro __using__(_options) do
    quote do
      Enum.each(Mix.Task.supported_attributes(), &Module.register_attribute(__MODULE__, &1, persist: true))
      @behaviour Mix.Task
    end
  end
end

defmodule Mix.Task.Compiler do
  @callback run([binary]) :: any
  @callback manifests() :: [Path.t()]
  @callback diagnostics() :: [term]
  @callback clean() :: any
  @optional_callbacks clean: 0, manifests: 0, diagnostics: 0
  defmacro __using__(_options) do
    quote do
      Enum.each(Mix.Task.supported_attributes(), &Module.register_attribute(__MODULE__, &1, persist: true))
      @behaviour Mix.Task.Compiler
    end
  end
end

defmodule Mix.Project do
  defmacro __using__(_options) do
    quote do
      @after_compile Mix.Project
    end
  end
  def __after_compile__(environment, _binary) do
    config = apply(environment.module, :project, [])
    Process.put(:struo_mix_projects, [{environment.module, config} | Process.get(:struo_mix_projects, [])])
  end
end

defmodule StruoOwnedMix.Loader do
  def start_limits do
    heap = %{size: 16_000_000, kill: true, error_logger: false, include_shared_binaries: true}
    :erlang.system_flag(:max_heap_size, heap)
    Process.flag(:max_heap_size, heap)
    owner = self()
    deadline = System.monotonic_time(:millisecond) + 30_000
    spawn(fn -> watch(Process.monitor(owner), deadline) end)
  end

  defp watch(owner, deadline) do
    receive do
      {:DOWN, ^owner, :process, _, :killed} ->
        IO.puts(:stderr, "mix.evaluation_memory_limit: evaluator heap limit exceeded")
        System.halt(125)
      {:DOWN, ^owner, :process, _, _} -> :ok
    after
      10 ->
        cond do
          System.monotonic_time(:millisecond) >= deadline ->
            IO.puts(:stderr, "mix.evaluation_timeout: owned manifest evaluation exceeded 30000ms")
            System.halt(124)
          :erlang.memory(:total) > 192 * 1024 * 1024 ->
            IO.puts(:stderr, "mix.evaluation_memory_limit: evaluator VM exceeded 192MiB")
            System.halt(125)
          true -> watch(owner, deadline)
        end
    end
  end

  def defaults do
    [app: nil, aliases: [], build_per_environment: true, build_scm: Mix.SCM.Path,
     config_path: "config/config.exs", consolidate_protocols: true, deps: [],
     deps_path: "deps", elixirc_paths: ["lib"], erlc_paths: ["src"],
     erlc_include_path: "include", erlc_options: [], lockfile: "mix.lock",
     start_permanent: false]
  end

  defp reject_native_module(module) do
    if MapSet.member?(:persistent_term.get(:struo_native_mix_modules), Atom.to_string(module)),
      do: raise("mix.unsupported_api: cannot compile reserved native Mix module #{inspect(module)}")
  end

  def trace(:defmodule, environment) do
    reject_native_module(environment.module)
    :ok
  end
  def trace({:on_module, binary, _}, _environment) do
    {:ok, {module, digest}} = :beam_lib.md5(binary)
    reject_native_module(module)
    :persistent_term.put({:struo_owned_mix_module, module}, digest)
    :ok
  end
  def trace(_, _), do: :ok

  def project(manifest, environment) do
    :persistent_term.put(:struo_mix_env, environment)
    :persistent_term.put(:struo_mix_target, String.to_atom(System.get_env("MIX_TARGET") || "host"))
    Process.put(:struo_mix_projects, [])
    File.cd!(Path.dirname(manifest), fn ->
      try do
        ast = manifest |> File.read!() |> Code.string_to_quoted!(file: manifest)
        Code.compile_quoted(ast, manifest)
        config = case Process.get(:struo_mix_projects) do
          [{_project, config}] -> config
          _ -> raise "mix.owned_loader: expected exactly one use Mix.Project in #{manifest}"
        end
        unless Keyword.keyword?(config), do: raise("mix.owned_loader: project/0 must return a keyword list")
        if Enum.any?(:code.all_loaded(), fn {module, _} ->
          (module == Mix or String.starts_with?(Atom.to_string(module), "Elixir.Mix.")) and
            :persistent_term.get({:struo_owned_mix_module, module}, nil) != module.module_info(:md5)
        end), do: raise("mix.unsupported_api: manifest loaded a native Mix module")
        defaults()
        |> Keyword.merge(Keyword.drop(config, [:build_scm, :deps_app_path, :deps_build_path]))
        |> Keyword.merge(env: environment)
      rescue
        error in [UndefinedFunctionError] ->
          raise "mix.unsupported_api: #{Exception.message(error)}; Struo owns project evaluation and does not fall back to native Mix"
        error in [CompileError] ->
          raise "mix.unsupported_manifest: #{Exception.message(error)}; project DSL macros must use the owned Mix.Project entry point"
      end
    end)
  end

  def apps_paths(config, directory) do
    if root = config[:apps_path] do
      apps = config[:apps] || case File.ls(Path.join(directory, root)) do
        {:ok, apps} -> Enum.sort(apps)
        {:error, :enoent} -> []
        {:error, reason} -> raise File.Error, reason: reason, action: "list directory", path: root
      end
      Map.new(for app <- apps,
        path = Path.join(root, to_string(app)),
        File.regular?(Path.join([directory, path, "mix.exs"])), do: {to_string(app), path})
    else
      %{}
    end
  end

  def lock(path) do
    case File.read(path) do
      {:error, :enoent} -> %{}
      {:error, reason} -> raise File.Error, reason: reason, action: "read file", path: path
      {:ok, text} ->
        ast = Code.string_to_quoted!(text, file: path)
        unless Macro.quoted_literal?(ast), do: raise("mix.unsupported_lock: lockfile must contain a literal map, not executable code")
        {value, []} = Code.eval_quoted(ast, [], file: path)
        unless is_map(value), do: raise("mix.unsupported_lock: lockfile must contain a map")
        value
    end
  end

  def rebar_config do
    config = case :file.consult(~c"rebar.config") do
      {:ok, value} -> value
      {:error, :enoent} -> []
      {:error, reason} -> raise "mix.rebar_config: #{inspect(reason)}"
    end
    if File.regular?("rebar.config.script") do
      bindings = :erl_eval.new_bindings()
      bindings = :erl_eval.add_binding(:CONFIG, config, bindings)
      bindings = :erl_eval.add_binding(:SCRIPT, ~c"rebar.config.script", bindings)
      case :file.script(~c"rebar.config.script", bindings) do
        {:ok, config} -> config
        {:error, reason} -> raise "mix.rebar_config: #{inspect(reason)}"
      end
    else
      config
    end
  end

  def rebar_dependency(app) when is_atom(app), do: {app, override: true}
  def rebar_dependency({app, requirement}) when is_list(requirement),
    do: {app, to_string(requirement), override: true}
  def rebar_dependency({app, source}) when is_tuple(source),
    do: rebar_dependency({app, nil, source, []})
  def rebar_dependency({app, requirement, source}),
    do: rebar_dependency({app, requirement, source, []})
  def rebar_dependency({app, requirement, source, options}) do
    source = case source do
      {:pkg, package} -> [hex: package]
      {:git, url} -> [git: to_string(url)]
      {:git, url, {kind, value}} when kind in [:branch, :tag, :ref] ->
        [git: to_string(url)] ++ [{kind, to_string(value)}]
      {:git, url, ref} -> [git: to_string(url)] ++ if(ref == "", do: [branch: "HEAD"], else: [ref: to_string(ref)])
      other -> raise "mix.unsupported_rebar_source: #{inspect(other)}"
    end
    options = [override: true] ++ source ++ if(:proplists.get_value(:raw, options, false), do: [compile: false], else: [])
    if requirement do
      requirement = to_string(requirement)
      unless match?({:ok, _}, Version.parse_requirement(requirement)),
        do: raise("mix.unsupported_requirement: Rebar regular-expression requirements are not supported")
      {app, requirement, options}
    else
      {app, options}
    end
  end
end
for module <- [Mix, Mix.Error, Mix.Project, Mix.Task, Mix.Task.Compiler] do
  :persistent_term.put({:struo_owned_mix_module, module}, module.module_info(:md5))
end
Code.put_compiler_option(:tracers, [StruoOwnedMix.Loader | Code.get_compiler_option(:tracers)])
StruoOwnedMix.Loader.start_limits()
"""

def _mix_manifest_reader_source():
    return _mix_owned_evaluator_source() + _mix_publication_check_source() + """
[manifest, lockfile | environments] = System.argv()
manifest = Path.expand(manifest)
lockfile = Path.expand(lockfile)
workspace_view = case System.get_env("STRUO_MIX_WORKSPACE_VIEW") do
  nil -> nil
  path -> Path.expand(path)
end
expected_manifest = case System.get_env("STRUO_MIX_EXPECTED_MANIFEST") do
  nil -> nil
  path -> Path.expand(path)
end

normalize = fn value, recur ->
  cond do
    is_nil(value) -> :null
    is_boolean(value) or is_binary(value) or is_number(value) -> value
    is_atom(value) -> Atom.to_string(value)
    is_tuple(value) -> value |> Tuple.to_list() |> Enum.map(&recur.(&1, recur))
    is_list(value) -> Enum.map(value, &recur.(&1, recur))
    is_map(value) and not is_struct(value) ->
      Map.new(value, fn {key, item} -> {to_string(key), recur.(item, recur)} end)
    true -> raise "Unsupported Mix declaration value: #{inspect(value)}"
  end
end

project_value = fn value, recur, seen ->
  encode = &recur.(&1, recur, seen)
  cond do
    is_atom(value) -> ["atom", Atom.to_string(value)]
    is_binary(value) -> ["binary", Base.encode64(value)]
    is_integer(value) -> ["integer", Integer.to_string(value)]
    is_float(value) -> ["float", :erlang.float_to_binary(value)]
    is_tuple(value) -> ["tuple", value |> Tuple.to_list() |> Enum.map(encode)]
    is_list(value) -> ["list", Enum.map(value, encode)]
    is_struct(value, Regex) ->
      encoded = ["regex", encode.(Regex.source(value)), encode.(Regex.opts(value))]
      regexes = Process.get(seen, %{})
      if Map.get(regexes, encoded, value) !== value,
        do: raise("Unsupported ambiguous compiled regex in Mix project configuration: #{inspect(value)}")
      Process.put(seen, Map.put(regexes, encoded, value))
      encoded
    is_map(value) and not is_struct(value) ->
      ["map", value |> Enum.map(fn {key, item} -> [encode.(key), encode.(item)] end) |> Enum.sort()]
    true -> raise "Unsupported nonserializable Mix project configuration: #{inspect(value)}"
  end
end

project_config = fn value ->
  seen = make_ref()
  try do
    project_value.(value, project_value, seen)
  after
    Process.delete(seen)
  end
end

declaration = fn dependency ->
  {app, requirement, options} = case dependency do
    {app, options} when is_atom(app) and is_list(options) -> {app, nil, options}
    {app, requirement} when is_atom(app) and is_binary(requirement) -> {app, requirement, []}
    {app, requirement, options} when is_atom(app) and is_binary(requirement) and is_list(options) ->
      {app, requirement, options}
    _ -> raise "Unsupported Mix dependency declaration: #{inspect(dependency)}"
  end
  unless Keyword.keyword?(options), do: raise "Mix dependency options must be a keyword list"
  git_options = Keyword.take(options, [:branch, :ref, :tag, :sparse, :subdir, :depth])
  options = options |> Enum.reverse() |> Map.new()
  options = if options[:git] || options[:github], do: Map.put(options, :_mix_git_lock_options, git_options), else: options
  options = if Map.has_key?(options, :app), do: Map.put(options, :_mix_app, options[:app]), else: options
  options = if Map.has_key?(options, :system_env), do: Map.update!(options, :system_env, &Enum.to_list/1), else: options
  options = case {options[:path], workspace_view} do
    {path, view} when is_binary(path) and is_binary(view) ->
      if Path.type(path) == :absolute do
        root = Path.expand(view)
        unless String.starts_with?(Path.expand(path), root <> "/"),
          do: raise("Mix path dependency is outside the workspace source view")
        options |> Map.put(:path, Path.relative_to(Path.expand(path), root)) |> Map.put(:_mix_workspace_path, true)
      else
        options
      end
    _ -> options
  end
  options
  |> Map.put(:app, app)
  |> Map.put(:requirement, requirement)
  |> normalize.(normalize)
end

loaded = Map.new(environments, fn environment ->
  env = String.to_atom(environment)
  source_app = System.get_env("STRUO_MIX_SOURCE_APP")
  source_manager = System.get_env("STRUO_MIX_SOURCE_MANAGER")
  rebar = source_manager == "rebar3" or (!File.regular?(manifest) and source_app && Enum.any?(["rebar", "rebar.config", "rebar.config.script", "rebar.lock"], &File.regular?(Path.join(Path.dirname(manifest), &1))))
  value = if rebar do
    File.cd!(Path.dirname(manifest), fn ->
      config = StruoOwnedMix.Loader.rebar_config()
      if config[:overrides] not in [nil, []], do: raise("Graph Rebar source overrides are not supported yet")
      app = String.to_atom(source_app)
      app_file = Enum.find(["src/#{app}.app.src", "ebin/#{app}.app"], &File.regular?/1) || raise("Rebar source has no application metadata for #{app}")
      {:ok, [{:application, ^app, properties}]} = :file.consult(String.to_charlist(app_file))
      %{
        "app" => source_app, "version" => to_string(properties[:vsn]),
        "project" => project_config.(config),
        "declarations" => Enum.map(config[:deps] || [], fn dep ->
          dep = StruoOwnedMix.Loader.rebar_dependency(dep)
          value = declaration.(dep)
          if value["git"] || value["github"], do: Map.put(value, "_mix_parent_manager", "rebar3"), else: value
        end),
        "manager" => "rebar3", "apps_paths" => %{}, "deps_path" => "deps",
        "mix_env" => environment, "mix_target" => System.get_env("MIX_TARGET") || "host"
      }
    end)
  else
    config = StruoOwnedMix.Loader.project(manifest, env)
    %{
      "app" => normalize.(config[:app], normalize),
      "version" => config[:version],
      "manager" => "mix",
      "project" => project_config.(Keyword.drop(config, [:deps])),
      "declarations" => Enum.map(config[:deps] || [], declaration),
      "apps_paths" => StruoOwnedMix.Loader.apps_paths(config, Path.dirname(manifest)),
      "deps_path" => config[:deps_path] || "deps",
      "mix_env" => environment,
      "mix_target" => System.get_env("MIX_TARGET") || "host"
    }
  end
  {environment, value}
end)
lock = StruoOwnedMix.Loader.lock(lockfile)
manifest_bytes = if File.regular?(manifest) do
  File.read!(manifest)
else
  path = Path.join(Path.dirname(manifest), "rebar.config")
  case File.read(path) do
    {:ok, bytes} -> bytes
    {:error, :enoent} -> ""
    {:error, reason} -> raise File.Error, reason: reason, action: "read file", path: path
  end
end
result = %{
  "manifest" => manifest_bytes,
  "lockfile" => if(File.regular?(lockfile), do: File.read!(lockfile), else: ""),
  "lock" => normalize.(lock, normalize),
  "retained_terms" => Map.new(lock, fn {app, term} ->
    {to_string(app), inspect(term, limit: :infinity, printable_limit: :infinity, charlists: :as_lists)}
  end),
  "environments" => loaded
}
encoded = result |> :json.encode() |> IO.iodata_to_binary()
if expected_manifest && :json.decode(File.read!(expected_manifest)) !== :json.decode(encoded) do
  raise "Mix manifest changes in its declared source projection; include its supporting files in resolver_inputs. Empty-directory context and location-dependent configuration are unsupported"
end
check_preimages.()
IO.binwrite(encoded)
"""
