def _js_berry_configuration(ctx, root, registries):
    config = yaml_decode(ctx["files"].get(".yarnrc.yml") or "{}") or {}
    allowed = ["nodeLinker", "enableGlobalCache", "cacheFolder", "compressionLevel", "npmRegistryServer", "unsafeHttpWhitelist"]
    if any([key not in allowed for key in config]) or config.get("nodeLinker") not in ["node-modules", "pnpm"] or config.get("compressionLevel", 0) != 0 or (ctx["files"].get(".yarnrc") or "").strip():
        _diagnostic_fail("javascript.berry_configuration", "resolution", "Berry updates require the node-modules/pnpm linker, compressionLevel 0 and supported public registry configuration only.", ["Use a frozen lock for unsupported policies"])
    if config.get("npmRegistryServer"):
        registries[""] = config["npmRegistryServer"]
    yarn = ctx["attrs"].get("berry_yarn") or ""
    if not yarn:
        _diagnostic_fail("javascript.berry_tool", "berry_yarn", "Berry updates require the Yarn 4.19.0 CLI JavaScript file.", ["Set `berry_yarn` to the installed Yarn 4.19.0 CLI JS file"])
    if root.get("packageManager") != "yarn@4.19.0":
        _diagnostic_fail("javascript.berry_tool", "berry_yarn", "Berry update cache encoding is pinned to Yarn 4.19.0.", ["Use packageManager yarn@4.19.0 with that exact CLI"])
    return yarn

def _js_berry_acquisitions(ctx, args, result):
    targets = []
    acquisitions = {}
    for locator, archive in sorted(result["archives"].items()):
        archive = {key: value for key, value in archive.items() if key != "expected_checksum"}
        target = "js.berry." + content_sha256(_json_encode([locator, archive, args["berry_yarn"]]))
        acquisitions[locator] = target
        targets.append({"name": target, "kind": "javascript_berry_package", "attrs": dict(archive, locator = locator, berry_yarn = args["berry_yarn"], _dependency_inventory = _js_dependency_inventory(ctx, archive))})
    after = ["./" + target for target in sorted(acquisitions.values())] + ctx["after"]
    return {"targets": targets, "deferred": [defer_graph(
        key = _js_resolution_member_key(args["member"]) + ".berry.cache",
        after = after,
        implementation = "javascript_finalize_berry_member",
        promises = {_js_member_target(args["member"]): "javascript_node_modules", _js_resolution_member_key(args["member"]): "javascript_lockfile"},
        read = {"./" + target: ["checksum.json"] for target in acquisitions.values()},
        args = {"request": args, "result": result, "acquisitions": acquisitions},
    )]}

def javascript_finalize_berry_member(ctx):
    args = ctx["args"]["request"]
    result = ctx["args"]["result"]
    model = _js_new_model("berry", "isolated" if (yaml_decode(args["files"].get(".yarnrc.yml") or "{}") or {}).get("nodeLinker") == "pnpm" else "hoisted")
    by_descriptor = {}
    for descriptor, entry in result["entries"].items():
        locator = entry["resolution"]
        name, reference = _js_split_name(locator)
        if reference.startswith("workspace:"):
            member = reference[len("workspace:"):]
            by_descriptor[descriptor] = "link:" + ("" if member == "." else member)
        else:
            target = ctx["args"]["acquisitions"][locator]
            records = ctx["inputs"][_js_join(ctx["label"]["package"], target)]
            checksum = json_decode(_js_resolution_file(records, "checksum.json"))["checksum"]
            if entry.get("checksum") and entry["checksum"] != checksum:
                _diagnostic_fail("javascript.berry_checksum", "lockfile", "Berry retained cache checksum does not match the verified archive.", ["Restore the matching registry archive or explicitly refresh the native lock"])
            entry["checksum"] = checksum
            key = _js_add_package(model, name, entry["version"], locator, checksum)
            model["packages"][key]["target"] = target
            model["nodes"][key] = {"package": key, "name": name, "locator": locator, "deps": {}, "peers": {}, "peer_meta": {}, "optional": {alias: True for alias, meta in (entry.get("dependenciesMeta") or {}).items() if meta.get("optional")}}
            by_descriptor[descriptor] = "node:" + key
    for descriptor, entry in result["entries"].items():
        reference = by_descriptor[descriptor]
        dependencies = {name: by_descriptor.get(name + "@" + spec) or "missing:" + name for name, spec in (entry.get("dependencies") or {}).items()}
        if reference.startswith("link:"):
            model["importers"][reference[len("link:"):]] = {"deps": dependencies, "locked": entry.get("dependencies") or {}, "optional": {alias: True for alias, meta in (entry.get("dependenciesMeta") or {}).items() if meta.get("optional")}}
        else:
            model["nodes"][reference[len("node:"):]]["deps"] = dependencies
    model_ctx = dict(ctx, files = args["files"])
    _js_validate_edges(model_ctx, model)
    emitted = _js_dependency_targets(model_ctx, model, args["lockfile"], only_member = args["member"])
    lock_target = _js_resolution_member_key(args["member"])
    for target in emitted["targets"]:
        if target["kind"] == "javascript_node_modules":
            target.setdefault("dependencies", {})["resolution"] = ["./" + lock_target]
    emitted["targets"].append({"name": lock_target, "kind": "javascript_lockfile", "deps": ctx["after"], "attrs": {"content": _js_berry_encode(result["entries"], {"version": 10, "cacheKey": "10c0"}), "filename": "yarn.lock"}})
    return {"targets": emitted["targets"]}

def javascript_merge_berry_locks(ctx):
    entries = {}
    for producer in sorted(ctx["inputs"]):
        lock = yaml_decode(_js_resolution_file(ctx["inputs"][producer], "yarn.lock"))
        for descriptor, entry in _js_berry_entries(lock).items():
            if descriptor in entries and entries[descriptor] != entry:
                fail("Berry resolution branches disagree about `" + descriptor + "`")
            entries[descriptor] = entry
    original = ctx["args"]["original"]
    previous = yaml_decode(original) if original else {}
    metadata = {"version": 10, "cacheKey": "10c0"}
    content = original if entries == _js_berry_entries(previous) and previous.get("__metadata") == metadata else _js_berry_encode(entries, metadata)
    return {"targets": [{"name": "js.lockfile", "kind": "javascript_lockfile", "deps": ctx["after"], "attrs": {
        "content": content,
        "filename": "yarn.lock",
        "source": ctx["args"]["lockfile"],
        "source_guards": ctx["args"]["source_guards"],
        "source_digest": content_digest(original, "sha256") if ctx["args"]["original_exists"] else "",
    }}]}

_JS_BERRY_CONVERTER = '''module.exports = {
  name: 'struo-berry-cache',
  factory: require => {
    const {Command, Option} = require('clipanion');
    const {Configuration, Cache, structUtils, tgzUtils, hashUtils} = require('@yarnpkg/core');
    const {npath, xfs} = require('@yarnpkg/fslib');
    const fs = require('fs');
    const path = require('path');
    const zlib = require('zlib');
    class Convert extends Command {
      static paths = [['struo-convert']];
      args = Option.Rest();
      async execute() {
        const [source, output, locatorString] = this.args;
        if (fs.statSync(source).size > 8 * 1024 * 1024) throw Error('Berry compressed archive exceeds 8 MiB');
        const bytes = fs.readFileSync(source);
        zlib.gunzipSync(bytes, {maxOutputLength: 32 * 1024 * 1024});
        const cwd = npath.toPortablePath(process.cwd());
        const configuration = Configuration.create(cwd, null);
        configuration.use('struo', {compressionLevel: 0, taskPoolMode: 'async', taskPoolConcurrency: '1'}, cwd);
        const locator = structUtils.parseLocator(locatorString);
        const archive = await tgzUtils.convertToZip(bytes, {configuration, prefixPath: structUtils.getIdentVendorPath(locator), stripComponents: 1});
        const archivePath = archive.getRealPath();
        archive.saveAndClose();
        try {
          const {cacheKey} = Cache.getCacheKey(configuration);
          const checksum = `${cacheKey}/${await hashUtils.checksumFile(archivePath)}`;
          fs.mkdirSync(output, {recursive: true});
          fs.copyFileSync(archivePath, path.join(output, 'archive.zip'));
          const cache = new Cache(npath.toPortablePath(output), {configuration});
          fs.writeFileSync(path.join(output, 'checksum.json'), JSON.stringify({checksum, filename: cache.getChecksumFilename(locator, checksum)}));
        } finally { await xfs.removePromise(require('@yarnpkg/fslib').ppath.dirname(archivePath)); }
      }
    }
    return {commands: [Convert]};
  }
};
'''

_JS_BERRY_LAUNCHER = '''import path from 'node:path';
import {spawnSync} from 'node:child_process';
const [yarn, plugin, source, output, locator] = process.argv.slice(2);
const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !key.startsWith('YARN_')));
Object.assign(env, {YARN_PLUGINS: path.resolve(plugin), YARN_RC_FILENAME: '.struo-unused-yarnrc.yml', YARN_IGNORE_PATH: '1', YARN_ENABLE_TELEMETRY: '0'});
const version = spawnSync(process.execPath, [path.resolve(yarn), '--version'], {env, cwd: path.dirname(path.resolve(plugin)), encoding: 'utf8'});
if (version.status !== 0 || version.stdout.trim() !== '4.19.0') throw Error('Berry cache encoding requires Yarn 4.19.0');
const result = spawnSync(process.execPath, ['--max-old-space-size=256', path.resolve(yarn), 'struo-convert', path.resolve(source), path.resolve(output), locator], {env, cwd: path.dirname(path.resolve(plugin)), stdio: 'inherit'});
if (result.error) throw result.error;
if (result.signal) throw Error(`Berry conversion terminated by ${result.signal}`);
process.exit(result.status ?? 1);
'''

def _javascript_berry_package_impl(ctx):
    yarn = _configured_attr(ctx, "berry_yarn", "")
    yarn = yarn if yarn.startswith("/") else _js_owner_path(ctx, yarn)
    node = _js_node(ctx)
    source = ctx["build_dir"] + "/source.tgz"
    output = ctx["build_dir"] + "/cache"
    plugin = ctx["scratch_dir"] + "/berry-plugin.cjs"
    launcher = ctx["scratch_dir"] + "/berry-launcher.mjs"
    yarn_source = host_file_read(yarn)
    yarn = ctx["scratch_dir"] + "/yarn.cjs"
    write_path(yarn, yarn_source)
    write_path(plugin, _JS_BERRY_CONVERTER)
    write_path(launcher, _JS_BERRY_LAUNCHER)
    download(urls = [_configured_attr(ctx, "url", "")], destination = source, integrity = _configured_attr(ctx, "integrity", ""), identifier = ctx["label"]["id"] + ":download")
    run_action(
        argv = [node, launcher, yarn, plugin, source, execution_path(output), _configured_attr(ctx, "locator", "")],
        inputs = [launcher, plugin, source, yarn],
        outputs = [output],
        clean_paths = [output],
        resources = {"memory_bytes": 512 * 1024 * 1024},
        toolchain_identity = "struo.javascript.berry.cache.v1\x00" + _js_node_identity(node) + "\x00" + content_digest(yarn_source, "sha256"),
        identifier = ctx["label"]["id"] + ":cache",
    )
    root = ctx["build_dir"] + "/package"
    extract_archive(source = output + "/archive.zip", destination = root, format = "zip", strip_components = 1 + len(_configured_attr(ctx, "name", "").split("/")), identifier = ctx["label"]["id"] + ":extract")
    return {"label_id": ctx["label"]["id"], "target_kind": "javascript_berry_package", "javascript_package_root": root, "materialize_before_dependent_analysis": True}

javascript_berry_package = target_kind(
    docs = "An integrity-pinned npm archive converted to Yarn 4.19.0's deterministic cache ZIP without native dependency selection. Generated for Berry graph updates.",
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [attr(name, "string", required = True, configurable = False) for name in ["name", "version", "url", "integrity", "locator", "berry_yarn"]],
    providers = ["javascript_package", "javascript_resolution"],
    capabilities = [capability("build", ["default"])],
    tools = [_JS_DEPS_NODE_TOOL],
    examples = [example("javascript-resolution-berry", name = "Berry native cache", use_when = "Acquire a selected npm archive and encode its native Yarn cache checksum.")],
    impl = _javascript_berry_package_impl,
)
