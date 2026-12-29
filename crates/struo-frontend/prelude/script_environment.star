# From https://nodejs.org/dist/v{version}/SHASUMS256.txt, .tar.gz distributions.
_SCRIPT_NODE = {
    "22.24.0": {
        "darwin-arm64": "3c50870c74752340f1413be9b5005f1b1d71dbbe8e1a890a9425568614a75b5b",
        "darwin-x64": "c31d8e8e0312aa534472f9bbc08745cc00df11ec32038a29a52c34a486478741",
        "linux-arm64": "c43161714546e5d65752727747aa2cec49248b03429bc26d406a8c1b097cee85",
        "linux-x64": "041b90ba23e6cdf953295aa9eb437e4eba1e161eb492d52b63c1860ae428a463",
    },
    "26.10.0": {
        "darwin-arm64": "751fdf7439f115d87ee2a8f3f18c065b6151852068e3e666ac60ac2996f75ac9",
        "darwin-x64": "ebbe9ab9b58ad6bb54390d6e2c862c1afa7d4475fb7e8ae8146acde211bf70df",
        "linux-arm64": "423a41bff8e2a2fa15e702fefe2919ef95823b2378744daccb8439302534b44f",
        "linux-x64": "cb5c9ce9c80d7b8821e3a258543c71b939138cf17c74d5cc44bbe85d6dbc5ad8",
    },
}

def _script_npm_packages(ctx, names, platform):
    lock = workspace_root() + "/package-lock.json"
    if not host_file_exists(lock, no_follow = True) or host_symlink_target(lock):
        _diagnostic_fail("script.missing_lock", "uses", "`npm:` needs package-lock.json at the workspace root.", "Run `npm install --package-lock-only` and commit package-lock.json.")
    model = _js_read_npm(ctx, host_file_read(lock), {}, platform)
    importer = model["importers"].get("") or {}
    direct = importer.get("deps") or {}
    for name in names:
        if not (direct.get(name) or "").startswith("node:"):
            _diagnostic_fail("script.missing_package", "uses", "No locked direct dependency for `npm:" + name + "` on this platform.", "Add it to package.json and commit the updated package-lock.json.")
    importer["deps"] = {name: direct[name] for name in names}
    _js_validate_edges(ctx, model)
    nodes, members = _js_closure(model, "")
    if members != [""]:
        _diagnostic_fail("script.workspace_link", "uses", "Script programs need published packages, not workspace links.", "Use a published dependency in package-lock.json.")
    packages = {}
    for path in nodes:
        package = model["packages"][model["nodes"][path]["package"]]
        segments = path.removeprefix("node_modules/").split("/node_modules/")
        if not path.startswith("node_modules/") or not all([_js_canonical_name(part) for part in segments]) or not all([_js_canonical_name(alias) for alias in model["nodes"][path]["deps"]]):
            _diagnostic_fail("script.package_path", "uses", "Invalid installation path in package-lock.json.", "Regenerate package-lock.json.")
        if not package["url"].startswith(_JS_DEFAULT_REGISTRY) or not package["integrity"].startswith("sha512-"):
            _diagnostic_fail("script.package_source", "uses", "`" + path + "` needs an npm registry URL and SHA-512 integrity.", "Regenerate package-lock.json with the public npm registry.")
        packages[path] = package
    return packages

_SCRIPT_BINS = '''
const bin = path.join(root, "bin")
fs.mkdirSync(bin)
fs.copyFileSync(process.execPath, path.join(bin, "node"))
fs.chmodSync(path.join(bin, "node"), 0o755)
for (const name of process.argv.slice(5)) {
  const directory = path.join(root, "node_modules", name)
  const commands = Object.entries(bins(JSON.parse(fs.readFileSync(path.join(directory, "package.json"), "utf8"))))
  if (!commands.length) throw Error(`${name} provides no executable`)
  for (const [command, file] of commands) {
    const entry = fs.realpathSync(path.resolve(directory, file))
    const relative = path.relative(root, entry)
    if (!entry.startsWith(directory + path.sep) || !/^[a-zA-Z0-9_@./+-]+$/.test(relative) || !/^[a-zA-Z0-9_][a-zA-Z0-9_.-]*$/.test(command)) throw Error(`Invalid executable in ${name}`)
    const launcher = '#!/bin/sh\\nexec "${0%/*}/node" "${0%/*}/../' + relative + '" "$@"\\n'
    fs.writeFileSync(path.join(bin, command), launcher, {flag: 'wx', mode: 0o755})
  }
}
'''

def _script_environment_impl(ctx):
    uses = ctx["attr"]["uses"]
    versions = [use[5:] for use in uses if use.startswith("node@")]
    names = [use[4:] for use in uses if use.startswith("npm:") and len(use) > 4]
    if len(versions) != 1 or versions[0] not in _SCRIPT_NODE or len(names) + 1 != len(uses) or len(_unique(names)) != len(names) or not all([_js_canonical_name(name) for name in names]):
        _diagnostic_fail("script.invalid_use", "uses", "Expected one pinned Node version and distinct npm programs.", 'Use `# struo use "node@22.24.0"` and one `# struo use "npm:PACKAGE"` per command. Available versions: ' + ", ".join(sorted(_SCRIPT_NODE.keys())))
    machine = execution_platform() or {}
    os = {"macos": "darwin"}.get(machine.get("os"), machine.get("os") or "")
    arch = {"x86_64": "x64", "aarch64": "arm64"}.get(machine.get("arch"), machine.get("arch") or "")
    platform = os + "-" + arch
    version = versions[0]
    checksum = _SCRIPT_NODE[version].get(platform)
    if not checksum:
        _diagnostic_fail("script.platform", "uses", "No Node distribution for execution platform `" + platform + "`.", "Choose a Linux (glibc) or macOS worker on x86_64 or arm64.")
    packages = _script_npm_packages(ctx, names, (os, arch, "glibc")) if names else {}
    temp = ctx["scratch_dir"]
    node = temp + "/runtime"
    download(urls = ["https://nodejs.org/dist/v{0}/node-v{0}-{1}.tar.gz".format(version, platform)], integrity = {"sha256": checksum}, destination = node, extract = "tar.gz", strip_components = 1, executables = ["bin/node"], identifier = ctx["label"]["id"] + ":runtime")
    lines = []
    inputs = [node]
    for path in sorted(packages.keys()):
        package = packages[path]
        source = temp + "/" + content_sha256(package["integrity"])
        if source not in inputs:
            download(urls = [package["url"]], integrity = package["integrity"], destination = source, extract = "tar.gz", strip_components = 1, identifier = ctx["label"]["id"] + ":fetch:" + path)
            inputs.append(source)
        lines.append("C\t" + path + "\t" + source)
    plan = temp + "/layout.tsv"
    runner = temp + "/layout.mjs"
    write_path(plan, "\n".join(lines))
    write_path(runner, _JS_LAYOUT_SCRIPT + _SCRIPT_BINS)
    root = declare_output("environment")
    run_action(
        display_name = "Prepare script programs",
        argv = [execution_path(node + "/bin/node"), runner, plan, execution_path(root), "--programs"] + names,
        inputs = inputs + [runner, plan],
        outputs = [root],
        identifier = ctx["label"]["id"] + ":environment",
    )
    return {"label_id": ctx["label"]["id"], "artifact_root": root, "materialize_before_dependent_analysis": True}

script_environment = target_kind(
    docs = "The private directory of programs that a script requests with `# struo use`.",
    attrs = [attr("uses", "list<string>", required = True, docs = "Program requests from the script.", configurable = False)],
    providers = ["artifact"],
    verbs = [verb("build", ["default", "artifact"])],
    examples = [example("script-environment", name = "Pinned script runtime", use_when = "Prepare a runtime without installing it on the host.")],
    impl = _script_environment_impl,
)
