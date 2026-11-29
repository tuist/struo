def _js_package_components(model, nodes):
    selected = {key: True for key in nodes}
    edges = {key: [child for child in _js_lifecycle_edges(model, key) if child in selected] for key in nodes}
    reverse = {key: [] for key in nodes}
    edge_count = 0
    for key, children in edges.items():
        edge_count += len(children)
        for child in children:
            reverse[child].append(key)
    seen = {}
    finished = []
    limit = 2 * (len(nodes) + edge_count) + 1
    for first in nodes:
        pending = [(first, False)]
        for _ in range(limit):
            if not pending:
                break
            key, leave = pending.pop()
            if leave:
                finished.append(key)
            elif key not in seen:
                seen[key] = True
                pending.append((key, True))
                pending.extend([(child, False) for child in reversed(edges[key])])
    assigned = {}
    groups = []
    for first in reversed(finished):
        if first in assigned:
            continue
        group = []
        pending = [first]
        for index in range(len(nodes) + edge_count + 1):
            if index >= len(pending):
                break
            key = pending[index]
            if key in assigned:
                continue
            assigned[key] = True
            group.append(key)
            pending.extend(reverse[key])
        groups.append(sorted(group))
    return groups

def _js_lifecycle_disabled(ctx, model):
    files = ctx.get("files") or {}
    if model["manager"] == "bun":
        install = (toml_decode(files.get("bunfig.toml") or "") or {}).get("install") or {}
        if "ignoreScripts" in install:
            if type(install["ignoreScripts"]) != "bool":
                _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "Bun install.ignoreScripts must be Boolean.", ["Set install.ignoreScripts to true or false in bunfig.toml"])
            if install["ignoreScripts"]:
                return True
    if model["manager"] == "pnpm":
        workspace = yaml_decode(files.get("pnpm-workspace.yaml") or "{}") or {}
        root = _js_read_manifest(ctx, "") or {}
        manifest = root.get("pnpm") or {}
        if any([key in manifest for key in ["ignoreScripts", "ignoreDepScripts"]]):
            _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "pnpm package.json script suppression settings are not implemented.", ["Set ignore-scripts or ignore-dep-scripts in .npmrc instead"])
        if any([key in workspace for key in ["ignoreScripts", "ignoreDepScripts"]]) and (root.get("packageManager") or "").split("+")[0] != "pnpm@10.34.9":
            _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "Workspace script suppression requires pnpm 10.34.9; precedence for other versions is not verified.", ["Pin packageManager to pnpm@10.34.9 or set script suppression in .npmrc"])
    disabled = False
    dependency_disabled = False
    for raw in (files.get(".npmrc") or "").replace("\r", "\n").split("\n"):
        line = raw.strip().strip("\ufeff").strip()
        if not line or line.startswith("#") or line.startswith(";"):
            continue
        key, separator, value = line.partition("=")
        key = _js_pnpm_ini_text(_js_pnpm_ini_text(key).removesuffix("[]")).removesuffix("[]").replace("-", "").lower()
        if model["manager"] == "pnpm" and key in ["onlybuiltdependencies", "neverbuiltdependencies", "allowbuilds", "onlybuiltdependenciesfile", "dangerouslyallowallbuilds"]:
            _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "pnpm lifecycle approvals in .npmrc are not implemented.", ["Move explicit approvals into pnpm-workspace.yaml or package.json#pnpm"])
        if key == "ignorescripts" or model["manager"] == "pnpm" and key == "ignoredepscripts":
            value = _js_pnpm_ini_text(value).lower() if separator else "true"
            if value not in ["true", "false"]:
                _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "Script suppression settings must be explicit Booleans.", ["Set ignore-scripts or ignore-dep-scripts to true or false"])
            if key == "ignorescripts":
                disabled = value == "true"
            else:
                dependency_disabled = value == "true"
    if model["manager"] == "pnpm":
        for key in ["ignoreScripts", "ignoreDepScripts"]:
            if key not in workspace:
                continue
            if type(workspace[key]) != "bool":
                _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "pnpm workspace script suppression settings must be Boolean.", ["Set " + key + " to true or false in pnpm-workspace.yaml"])
            if key == "ignoreScripts":
                disabled = workspace[key]
            else:
                dependency_disabled = workspace[key]
    if model["manager"] == "yarn":
        for raw in (files.get(".yarnrc") or "").split("\n"):
            fields = raw.strip().split()
            if fields and fields[0].strip("\"'") in ["ignore-scripts", "--ignore-scripts", "--install.ignore-scripts"]:
                if len(fields) != 2 or fields[1].lower() not in ["true", "false"]:
                    _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "Yarn ignore-scripts must be an explicit Boolean.", ["Set ignore-scripts true or ignore-scripts false"])
                disabled = fields[1].lower() == "true"
    return disabled or dependency_disabled

def _js_lifecycle_policy(ctx, model):
    root = _js_read_manifest(ctx, "") or {}
    if _js_lifecycle_disabled(ctx, model):
        return {"default": False, "allowed": [], "denied": []}
    if model["manager"] == "berry":
        config = yaml_decode((ctx.get("files") or {}).get(".yarnrc.yml") or "{}") or {}
        allowed = []
        denied = []
        for spec, metadata in (root.get("dependenciesMeta") or {}).items():
            if "built" in metadata:
                if type(metadata["built"]) != "bool":
                    _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "Yarn dependenciesMeta.built must be Boolean.", ["Declare built: true or built: false"])
                (allowed if metadata["built"] else denied).append(spec)
        if type(config.get("enableScripts", True)) != "bool":
            _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "Yarn enableScripts must be Boolean.", ["Declare enableScripts: true or enableScripts: false"])
        return {"default": config.get("enableScripts", True), "allowed": allowed, "denied": denied}
    if model["manager"] == "pnpm":
        manifest = root.get("pnpm") or {}
        workspace = yaml_decode((ctx.get("files") or {}).get("pnpm-workspace.yaml") or "{}") or {}
        if "neverBuiltDependencies" in workspace and (root.get("packageManager") or "").split("+")[0] != "pnpm@10.34.9":
            _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "Workspace denylist policy requires pnpm 10.34.9; precedence for other versions is not verified.", ["Pin packageManager to pnpm@10.34.9 or declare neverBuiltDependencies in package.json#pnpm"])
        config = dict(manifest)
        config.update(workspace)
        if "allowBuilds" in config and any([key in config for key in ["onlyBuiltDependencies", "neverBuiltDependencies"]]) or "onlyBuiltDependencies" in config and "neverBuiltDependencies" in config:
            _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "Conflicting pnpm lifecycle authorization settings.", ["Use only one of allowBuilds, onlyBuiltDependencies or neverBuiltDependencies"])
        denylist = config.get("neverBuiltDependencies")
        if denylist != None and (type(denylist) != "list" or any([type(spec) != "string" for spec in denylist])):
            _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "pnpm neverBuiltDependencies must be a list of package names.", ["Use an empty list to permit all dependency builds or list packages whose builds must be skipped"])
        allowed = list(config.get("onlyBuiltDependencies") or [])
        denied = list(denylist or [])
        for spec, allow in (config.get("allowBuilds") or {}).items():
            if type(allow) != "bool":
                _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "pnpm allowBuilds entries must be Boolean values.", ["Approve or deny each dependency build explicitly"])
            (allowed if allow else denied).append(spec)
        if config.get("onlyBuiltDependenciesFile") or config.get("dangerouslyAllowAllBuilds"):
            _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "External or unrestricted pnpm build approvals are not implemented.", ["Use explicit onlyBuiltDependencies or allowBuilds entries"])
        version = (root.get("packageManager") or "pnpm@10").removeprefix("pnpm@").split(".")[0]
        return {"default": denylist != None or version == "9" and "onlyBuiltDependencies" not in config and "allowBuilds" not in config, "allowed": allowed, "denied": denied}
    if model["manager"] == "bun":
        return {"default": False, "allowed": root.get("trustedDependencies") or [], "denied": [], "unknown_default": "trustedDependencies" not in root}
    return {"default": True, "allowed": [], "denied": []}

def _js_lifecycle_match(spec, package):
    name, versions = _js_split_name(spec)
    if "*" in name:
        _diagnostic_fail("javascript.lifecycle_policy", "lockfile", "Wildcard lifecycle approvals are not implemented.", ["List exact package names, optionally with exact versions"])
    return name == package["name"] and (not versions or package["version"] in [version.strip() for version in versions.split("||")])

def _js_lifecycle_edges(model, key):
    nodes = {}
    members = {}
    pending = list(model["nodes"][key]["deps"].values())
    for index in range(_JS_FOREVER):
        if index >= len(pending):
            return sorted(nodes)
        ref = pending[index]
        if ref.startswith("node:"):
            nodes[ref[len("node:"):]] = True
        elif ref.startswith("link:"):
            member = ref[len("link:"):]
            if member not in members:
                members[member] = True
                pending.extend(model["importers"][member]["deps"].values())
    fail("JavaScript lifecycle workspace edges exceed the package limit")

def _js_package_build_closure(model, own):
    selected = {}
    members = {}
    pending = ["node:" + key for key in own]
    for index in range(_JS_FOREVER):
        if index >= len(pending):
            return (sorted(selected), sorted(members))
        ref = pending[index]
        if ref.startswith("link:"):
            member = ref[len("link:"):]
            if member not in members:
                members[member] = True
                pending.extend(model["importers"][member]["deps"].values())
            continue
        key = ref[len("node:"):]
        if key in selected:
            continue
        selected[key] = True
        pending.extend(model["nodes"][key]["deps"].values())
    fail("JavaScript lifecycle dependency closure exceeds the package limit")

def _js_lifecycle_targets(ctx, model, nodes):
    policy = _js_lifecycle_policy(ctx, model)
    npm_packages = None
    if model["manager"] == "npm":
        lockfile = (ctx.get("attrs") or {}).get("lockfile") or "package-lock.json"
        lock = (ctx.get("files") or {}).get(lockfile)
        if lock != None:
            npm_packages = json_decode(lock).get("packages")
    groups = _js_package_components(model, nodes)
    builds = {}
    targets = []
    context_entries = 0
    for group in reversed(groups):
        own = {}
        needs_context = False
        for key in group:
            package = model["packages"][model["nodes"][key]["package"]]
            allow = (policy["default"] or any([_js_lifecycle_match(spec, package) for spec in policy["allowed"]])) and not any([_js_lifecycle_match(spec, package) for spec in policy["denied"]])
            metadata = npm_packages.get(key) if npm_packages != None else None
            has_install_script = metadata.get("hasInstallScript", False) if metadata != None else None
            needs_context = needs_context or allow and has_install_script != False
            own[key] = {"path": "node_modules/.pnpm/" + _js_store_dir(key) + "/node_modules/" + model["nodes"][key]["name"], "allowed": allow, "honor_gypfile": model["manager"] == "npm", "has_install_script": has_install_script}
        if needs_context:
            closure, members = _js_package_build_closure(model, group)
            copies, links, bins = _js_isolated_plan(model, closure, members)
        else:
            closure, members = group, []
            copies = [(own[key]["path"], model["nodes"][key]["package"]) for key in group]
            links, bins = [], []
        for entry in own.values():
            entry["context"] = needs_context
        context_entries += len(copies) + len(links) + len(bins)
        if context_entries > 100000:
            _diagnostic_fail("javascript.lifecycle_context_limit", "lockfile", "JavaScript lifecycle contexts exceed 100000 materialization entries for this resolver.", ["Split independent dependency owners or reduce the dependency closure before using graph-owned lifecycle builds"])
        package_paths = {"node_modules/.pnpm/" + _js_store_dir(key) + "/node_modules/" + model["nodes"][key]["name"]: key for key in closure}
        plan = []
        deps = []
        for path, package in copies:
            fetch = _js_package_target(model, package)
            deps.append("./" + fetch)
            key = package_paths[path]
            plan.append("\t".join(["C", path, fetch] + ([builds[key], key] if key not in group else [])))
        plan.extend(["L\t" + path + "\t" + destination for path, destination in links])
        plan.extend(["B\t" + directory + "\t" + alias for directory, alias in bins])
        target = {
            "kind": "javascript_package_build",
            "deps": _unique(sorted(deps)),
            "srcs": [_js_join(member, "**/*") for member in members],
            "dependencies": {"builds": ["./" + name for name in sorted({builds[key]: True for key in closure if key not in group})]},
            "attrs": {"_plan": plan, "_own": _json_encode(own), "_unknown_policy": policy.get("unknown_default", False), "_excluded_members": [_js_join(member, "**/*") for member in sorted(model["importers"]) if member and member not in members]},
        }
        target["name"] = "js.build." + content_sha256(_json_encode(target))[:24]
        for key in group:
            builds[key] = target["name"]
        targets.append(target)
    return (targets, builds)

def _js_materialization_lines(ctx):
    roots = {dep["label_id"]: dep["javascript_package_root"] for dep in ctx["deps"] if dep.get("javascript_package_root")}
    built = {}
    for dep in ctx["deps_by_role"].get("builds", []):
        built.update(dep["javascript_built_packages"])
    lines = []
    inputs = []
    for line in _configured_attr(ctx, "_plan", []):
        fields = line.split("\t")
        if fields[0] == "C":
            label = _js_join(ctx["label"]["package"], fields[2])
            root = built.get(fields[4]) if len(fields) == 5 else roots.get(label)
            if root == None:
                fail(ctx["label"]["id"] + ": missing package materialization for `" + fields[2] + "`")
            inputs.append(root)
            line = "C\t" + fields[1] + "\t" + root
        lines.append(line)
    return (lines, _unique(inputs))

def _js_requires_lifecycle_execution(lines, own):
    paths = {entry["path"]: entry for entry in own.values()}
    required = False
    for line in lines:
        fields = line.split("\t")
        if fields[0] != "C" or fields[1] not in paths or not paths[fields[1]]["allowed"]:
            continue
        manifest = json_decode(host_file_read(workspace_root() + "/" + fields[2] + "/package.json"))
        required = required or any([(manifest.get("scripts") or {}).get(name) for name in ["preinstall", "install", "postinstall"]])
    return required

def _javascript_package_build_impl(ctx):
    lines, inputs = _js_materialization_lines(ctx)
    node = _js_node(ctx)
    shell = _resolve_host_executable("sh")
    if not shell:
        _diagnostic_fail("javascript.lifecycle_shell", "deps", "Dependency lifecycle scripts require a shell toolchain.", ["Make sh available through the execution toolchain"])
    own = json_decode(_configured_attr(ctx, "_own", "{}"))
    root = ctx["build_dir"] + "/packages"
    work = ctx["scratch_dir"] + "/work"
    home = ctx["scratch_dir"] + "/home"
    plan = ctx["scratch_dir"] + "/layout.tsv"
    linker = ctx["scratch_dir"] + "/link.mjs"
    runner = ctx["scratch_dir"] + "/build.mjs"
    config = ctx["scratch_dir"] + "/build.json"
    confined = _js_requires_lifecycle_execution(lines, own)
    tar = _resolve_host_executable("tar") if confined else ""
    if confined and not tar:
        _diagnostic_fail("javascript.lifecycle_archive", "deps", "Confined dependency lifecycle builds require an archive writer.", ["Make tar available through the execution toolchain"])
    archive = ctx["build_dir"] + "/packages.tar"
    outputs = {key: root + "/" + content_sha256(key)[:24] for key in own}
    excludes = _configured_attr(ctx, "_excluded_members", []) + ["**/node_modules/**", "**/.struo/**", "**/.git/**", "**/.env*", "**/.npmrc", "**/.yarnrc*", "**/.netrc"]
    sources = glob(ctx["srcs"], exclude = excludes, ignore_symlinks = True)
    prefix = ctx["label"]["package"] + "/" if ctx["label"]["package"] else ""
    files = [[source, source.removeprefix(prefix)] for source in sources]
    write_path(plan, "\n".join(lines) + "\n")
    write_path(linker, _JS_LAYOUT_SCRIPT)
    write_path(runner, _JS_PACKAGE_BUILD_SCRIPT)
    write_path(config, _json_encode({"target": ctx["label"]["id"], "own": own, "outputs": outputs, "files": files, "confined": confined, "unknown_policy": _configured_attr(ctx, "_unknown_policy", False)}))
    run_action(
        argv = [node, execution_path(runner), execution_path(config), execution_path(linker), execution_path(plan), private_path("layout") if confined else execution_path(work), private_path("packages") if confined else execution_path(root), shell, execution_path(""), tar, private_path(archive) if confined else ""],
        inputs = [plan, linker, runner, config] + inputs + sources,
        outputs = [archive] if confined else [root],
        clean_paths = [] if confined else [root, work, home],
        create_dirs = [] if confined else [home],
        cwd = private_path("cwd") if confined else None,
        sandbox = "read-only-workspace" if confined else "off",
        env = {"HOME": private_path("home") if confined else execution_path(home), "PATH": _parent_dir(node) + ":/usr/bin:/bin", "CI": "1"},
        network = "deny",
        cacheable = not confined,
        toolchain_identity = "struo.javascript.package-build.v2\x00" + _js_node_identity(node) + "\x00" + host_os() + "\x00" + host_arch() + "\x00" + host_file_sha256(shell) + ("\x00" + tar + "\x00" + host_file_sha256(tar) if confined else ""),
        identifier = ctx["label"]["id"] + ":lifecycle",
    )
    if confined:
        extract_archive(source = archive, destination = root, format = "tar", identifier = ctx["label"]["id"] + ":publish")
    return {"label_id": ctx["label"]["id"], "javascript_built_packages": outputs}

_JS_PACKAGE_BUILD_SCRIPT = '''import fs from "node:fs"
import path from "node:path"
import {spawnSync} from "node:child_process"

const [configFile, linker, plan, work, output, shell, sourceRoot, tar, archive] = process.argv.slice(2)
const config = JSON.parse(fs.readFileSync(configFile, "utf8"))
fs.mkdirSync(process.env.HOME, {recursive:true})
const resolvedPlan = path.join(path.dirname(work), "resolved-layout.tsv")
fs.writeFileSync(resolvedPlan, fs.readFileSync(plan, "utf8").split("\\n").map(line => {
  const fields = line.split("\\t")
  if (fields[0] === "C") fields[2] = path.resolve(sourceRoot, fields[2])
  return fields.join("\\t")
}).join("\\n"))
const linked = spawnSync(process.execPath, [linker, resolvedPlan, work, "--lifecycle"], {stdio:"inherit"})
if (linked.status !== 0) process.exit(linked.status ?? 1)
fs.mkdirSync(output, {recursive:true})
const originalRoots = new Map(Object.entries(config.own).map(([key, entry]) => [key, fs.realpathSync(path.join(work, entry.path))]))
function validateLinks(directory, root) {
  for (const entry of fs.readdirSync(directory, {withFileTypes:true})) {
    const file = path.join(directory, entry.name)
    if (entry.isDirectory()) validateLinks(file, root)
    else if (entry.isSymbolicLink()) {
      const target = fs.readlinkSync(file)
      const resolved = path.resolve(path.dirname(file), target)
      let effective
      try { effective = fs.realpathSync.native(file) }
      catch { throw Error(`Lifecycle output link is dangling or cyclic: ${file} -> ${target}`) }
      if (path.isAbsolute(target) || resolved !== root && !resolved.startsWith(root + path.sep) || effective !== root && !effective.startsWith(root + path.sep))
        throw Error(`Lifecycle output link escapes package: ${file} -> ${target}`)
    } else if (!entry.isFile()) throw Error(`Lifecycle output is not a regular file, directory or contained link: ${file}`)
  }
}
try {
  for (const [source, relative] of config.files) {
    const destination = path.join(work, relative)
    fs.mkdirSync(path.dirname(destination), {recursive:true})
    fs.copyFileSync(path.resolve(sourceRoot, source), destination)
  }
  const packages = []
  for (const [key, entry] of Object.entries(config.own).sort(([a], [b]) => a < b ? -1 : 1)) {
    const cwd = path.join(work, entry.path)
    const manifest = JSON.parse(fs.readFileSync(path.join(cwd, "package.json"), "utf8"))
    const hooks = ["preinstall", "install", "postinstall"]
    const scripts = Object.fromEntries(hooks.filter(name => manifest.scripts?.[name]).map(name => [name, manifest.scripts[name]]))
    const nativeBuild = fs.existsSync(path.join(cwd, "binding.gyp")) && !scripts.preinstall && !scripts.install && !(entry.honor_gypfile && manifest.gypfile === false)
    if (config.unknown_policy && (nativeBuild || hooks.some(name => scripts[name])))
      throw Error(`Bun's built-in trust list is not modeled; explicitly declare trustedDependencies before building ${manifest.name}`)
    if (entry.allowed && nativeBuild)
      throw Error("struo.diagnostic.v1 " + JSON.stringify({code:"javascript.implicit_node_gyp", target:config.target, attribute:"deps", message:`Package ${manifest.name}@${manifest.version} requires implicit node-gyp toolchain inputs, which are not modeled`, repairs:["Model the native build with declared tools and outputs before enabling this dependency's lifecycle builds"]}))
    if (entry.allowed && entry.has_install_script === false && hooks.some(name => scripts[name]))
      throw Error("struo.diagnostic.v1 " + JSON.stringify({code:"javascript.lockfile_stale", target:config.target, attribute:"deps", message:`Package ${manifest.name}@${manifest.version} has lifecycle scripts missing from its lockfile metadata`, repairs:["Regenerate package-lock.json with npm install --package-lock-only"]}))
    if (entry.allowed && !config.confined && hooks.some(name => scripts[name]))
      throw Error(`Lifecycle scripts require confined execution: ${manifest.name}`)
    packages.push({entry, cwd, manifest:{name:manifest.name, version:manifest.version}, scripts, hooks, nativeBuild})
  }
  for (const {entry, cwd, manifest, scripts, hooks, nativeBuild} of packages) {
    if (entry.allowed) for (const name of hooks) {
      if (!scripts[name]) continue
      const bins = []
      for (let directory = cwd; directory.startsWith(work); directory = path.dirname(directory)) bins.push(path.join(directory, "node_modules/.bin"))
      const env = {...process.env, PATH:[...bins, process.env.PATH].join(path.delimiter), npm_lifecycle_event:name, npm_lifecycle_script:scripts[name], npm_package_json:path.join(cwd, "package.json"), npm_package_name:manifest.name, npm_package_version:manifest.version, npm_node_execpath:process.execPath, INIT_CWD:work}
      const result = spawnSync(shell, ["-c", scripts[name]], {cwd, env, stdio:"inherit"})
      if (result.error) throw result.error
      if (result.status !== 0) throw Error(`Lifecycle ${name} failed for ${manifest.name}: ${result.signal || result.status}`)
    }
    else if (nativeBuild || hooks.some(name => scripts[name])) console.warn(`Skipped unapproved dependency build: ${manifest.name}@${manifest.version}`)
  }
  fs.rmSync(output, {recursive:true, force:true})
  fs.mkdirSync(output, {recursive:true})
  for (const [key, entry] of Object.entries(config.own)) {
    const cwd = path.resolve(work, entry.path)
    if (!fs.lstatSync(cwd).isDirectory() || fs.realpathSync(cwd) !== originalRoots.get(key))
      throw Error(`Lifecycle output root is not its original package directory: ${cwd}`)
    validateLinks(originalRoots.get(key), originalRoots.get(key))
    const destination = path.join(output, path.basename(config.outputs[key]))
    fs.cpSync(cwd, destination, {recursive:true, dereference:false, verbatimSymlinks:true})
    validateLinks(destination, fs.realpathSync(destination))
  }
  if (config.confined) {
    const result = spawnSync(tar, ["-cf", archive, "-C", output, "--", ...Object.values(config.outputs).map(file => path.basename(file))], {stdio:"inherit"})
    if (result.error) throw result.error
    if (result.status !== 0) throw Error(`Lifecycle archive writer failed: ${result.signal || result.status}`)
  }
} finally { fs.rmSync(work, {recursive:true, force:true}) }
'''

javascript_package_build = target_kind(
    docs = "Builds an approved dependency component after its own packages and dependency builds are ready, preserving immutable fetched sources.",
    attrs = [
        attr("_plan", "list<string>", default = "[]", docs = "Resolver-owned dependency-context materialization plan.", configurable = False),
        attr("_own", "string", default = "\"{}\"", docs = "Resolver-owned package paths and lifecycle authorizations.", configurable = False),
        attr("_unknown_policy", "bool", default = "false", docs = "Reject lifecycle scripts whose native default trust policy is unknown.", configurable = False),
        attr("_excluded_members", "list<string>", default = "[]", docs = "Workspace source trees outside this component's dependency closure.", configurable = False),
    ],
    deps = [dep("deps", ["javascript_package"], "Immutable packages in this build's dependency closure."), dep("builds", ["javascript_built_packages"], "Completed dependency builds.")],
    providers = ["javascript_built_packages"],
    capabilities = [capability("build", ["default"])],
    tools = [_JS_DEPS_NODE_TOOL],
    examples = [example("javascript-dependencies-pnpm", name = "Dependency-context builds", use_when = "Materialize locked packages through graph-owned dependency builds.")],
    impl = _javascript_package_build_impl,
)
