import { StruoError } from "./error.mjs";
import { digestOf, validDigest } from "./reapi.mjs";

let initialized;
async function runtime() {
  const wasm = await import("./wasm/browser_build.js");
  initialized ??= wasm.default().catch(error => { initialized = undefined; throw error; });
  await initialized;
  return wasm;
}

export class BuildError extends StruoError {
  constructor(message, { kind = "invalidGraph", code = null, target = null, attribute = null, repairs = [], cause } = {}) {
    super(message, { cause });
    Object.assign(this, { name: "BuildError", kind, code, target, attribute, repairs });
  }
}

function diagnostic(error, target) {
  if (error instanceof BuildError) return error;
  const message = String(error);
  const payload = message.match(/struo\.diagnostic\.v1 (\{.*\})$/m)?.[1];
  if (payload && typeof error === "string") {
    const detail = JSON.parse(payload);
    return new BuildError(detail.message, { target, ...detail });
  }
  return new BuildError(message, { target, cause: error });
}

function validatePath(path) {
  if (!path || path.length > 512 || /[\\:\0]/.test(path) || path.split("/").some(part =>
    !part || /[. ]$/.test(part) || part.toLowerCase() === ".struo")) {
    throw new BuildError(`Invalid snapshot path: ${path}`);
  }
}

function checkFiles(files) {
  if (files == null || typeof files !== "object" || Array.isArray(files)) {
    throw new TypeError("files must be an object mapping paths to files");
  }
}

const exhausted = message => new BuildError(message, { kind: "exhausted" });

export class Graph {
  #files;
  #declarations;

  static fromWorkspace(path, files) {
    if (typeof path !== "string" || !path) throw new TypeError("expected a workspace path");
    checkFiles(files);
    if (path.startsWith("/")) throw new BuildError(`Invalid workspace path: ${path}`);
    const root = path.replace(/^(\.\/)+/, "").replace(/\/$/, "").replace(/(^|\/)struo\.star$/, "");
    const prefix = root && root !== "." ? `${root}/` : "";
    if (prefix) validatePath(root);
    if (Object.hasOwn(files, root) && files[root]?.directory !== true) throw new BuildError("a workspace file must be named struo.star");
    if (!Object.hasOwn(files, `${prefix}struo.star`)) throw new BuildError(`Missing module: ${prefix}struo.star`);
    return Graph.fromFiles(Object.fromEntries(Object.entries(files)
      .filter(([name]) => name.startsWith(prefix))
      .map(([name, value]) => [name.slice(prefix.length), value])));
  }

  static fromStarlark(source, files = {}) {
    if (typeof source !== "string") throw new TypeError("expected Starlark source text");
    if (Object.hasOwn(files, "struo.star")) throw new TypeError("supply struo.star only once");
    return Graph.fromFiles({ ...files, "struo.star": source });
  }

  static fromFiles(files) {
    checkFiles(files);
    const graph = new Graph();
    graph.#files = new Map(Object.entries(files).map(([path, file]) => {
      validatePath(path);
      return [path, typeof file === "function" ? file : structuredClone(file)];
    }));
    if (!graph.#files.has("struo.star")) graph.#declarations = [];
    return graph;
  }

  target(kind, name, args = {}) {
    if (!this.#declarations) throw new TypeError("the targets of a workspace are declared in its struo.star");
    if (typeof kind !== "string" || typeof name !== "string") throw new TypeError("a target needs a kind and a name, both strings");
    this.#declarations.push([kind, { ...args, name }]);
    return this;
  }

  async build({ targets = [], config = {}, remote, memoryLimit, timeoutMs, onEvent, signal, ...unknown } = {}) {
    const [key] = Object.keys(unknown);
    if (key !== undefined) throw new TypeError(`Graph#build has no option \`${key}\`; it takes targets, config, remote, memoryLimit, timeoutMs, onEvent and signal`);
    if (timeoutMs != null && (!Number.isSafeInteger(timeoutMs) || timeoutMs <= 0)) throw new TypeError("timeoutMs must be a positive integer");
    if (!remote?.run || !remote.putBlob || !remote.getBlob) throw new TypeError("remote must be a Compute");
    if (!Array.isArray(targets) || targets.some(name => typeof name !== "string")) throw new TypeError("targets must be an array of names");
    if (Object.keys(config).some(key => !["token", "os", "arch"].includes(key) || typeof config[key] !== "string")) {
      throw new BuildError("Browser builds support config keys token, os and arch", { kind: "misconfigured" });
    }
    memoryLimit ??= Math.floor((globalThis.navigator?.deviceMemory ?? 1) * 2 ** 30 * 2 / 3);
    if (!Number.isSafeInteger(memoryLimit) || memoryLimit <= 0) throw new TypeError("memoryLimit must be a positive integer");
    const slots = Math.max(1, Math.min(16, Math.floor(memoryLimit / (250 * 2 ** 20))));
    const controller = new AbortController();
    const stop = () => controller.abort(signal.reason);
    signal?.throwIfAborted();
    signal?.addEventListener("abort", stop, { once: true });
    const emit = event => {
      controller.signal.throwIfAborted();
      try { onEvent?.(event); } catch (error) { controller.abort(error); throw error; }
      controller.signal.throwIfAborted();
    };
    try {
      const wasm = await runtime();
      controller.signal.throwIfAborted();
      const files = new Snapshot(this.#files, remote, controller.signal, Math.floor(memoryLimit / slots));
      const platform = JSON.parse(wasm.configuration(config.os ?? "linux", config.arch ?? "", config.token));
      const declarations = await files.evaluate(wasm, this.#declarations, platform.tokens);
      const { nodes, requested, results } = await analyze(wasm, declarations, targets, platform, this.#files);
      emit({ type: "planned", count: nodes.length });
      const built = new Map();
      await wasm.schedule(JSON.stringify(nodes), async index => {
        const [name] = nodes[index];
        try {
          built.set(name, await execute(results.get(name), files, emit, !!onEvent, timeoutMs));
          return 0;
        } catch (error) {
          if (error instanceof BuildError) error.target ??= name;
          controller.abort(error instanceof BuildError ? error : new BuildError(String(error), { target: name, kind: "execution", cause: error }));
          return 1;
        }
      }, slots);
      controller.signal.throwIfAborted();
      return { targets: Object.fromEntries(requested.map(name => [name, built.get(name)])) };
    } catch (error) {
      controller.signal.throwIfAborted();
      throw diagnostic(error);
    } finally {
      signal?.removeEventListener("abort", stop);
    }
  }
}

class Snapshot {
  digests = new Map();

  constructor(files, remote, signal, limit) {
    Object.assign(this, { files: new Map(files), remote, signal, limit, moduleLimit: Math.min(128 * 1024, limit) });
  }

  async read(path, limit, module = false) {
    const tooLarge = () => exhausted(module
      ? `Starlark modules exceed their combined limit of ${this.moduleLimit} bytes at ${path}`
      : `${path} exceeds the input limit`);
    this.signal.throwIfAborted();
    let value = this.files.get(path);
    if (typeof value === "function") {
      let stop;
      const cancelled = new Promise((_, reject) => {
        stop = () => reject(this.signal.reason);
        this.signal.addEventListener("abort", stop, { once: true });
      });
      try { value = await Promise.race([cancelled, Promise.resolve().then(() => value(this.signal))]); }
      finally { this.signal.removeEventListener("abort", stop); }
    }
    this.signal.throwIfAborted();
    if (validDigest(value) && !module) return value;
    if (typeof value === "string" && value.length > limit) throw tooLarge();
    if (value?.base64 != null) {
      if (value.base64.length > 4 * Math.ceil(limit / 3)) throw tooLarge();
      value = Uint8Array.from(atob(value.base64), char => char.charCodeAt(0));
    }
    if (typeof value === "string") value = new TextEncoder().encode(value);
    if (value instanceof ArrayBuffer) value = new Uint8Array(value);
    if (!(value instanceof Uint8Array) && !validDigest(value)) throw new BuildError(`Missing or invalid file: ${path}`, { attribute: "srcs" });
    if ((value.byteLength ?? value.sizeBytes) > limit) throw tooLarge();
    return value;
  }

  async evaluate(wasm, declarations, tokens) {
    const paths = [], modules = Object.create(null);
    let remaining = this.moduleLimit;
    const imports = new Set(declarations ? [] : ["struo.star"]);
    for (const path of imports) {
      if (!this.files.has(path)) throw new BuildError(`Missing module: ${path}`);
      const value = await this.read(path, remaining, true);
      const bytes = validDigest(value) ? await this.remote.getBlob(value, { signal: this.signal }) : value;
      if (validDigest(value) && (bytes.length !== value.sizeBytes || (await digestOf(bytes)).hash !== value.hash)) {
        throw new BuildError(`Digest mismatch for ${path}`);
      }
      this.files.set(path, value);
      remaining -= bytes.length;
      modules[path] = new TextDecoder("utf-8", { fatal: true }).decode(bytes);
      for (const dependency of wasm.module_paths(path, modules[path])) {
        imports.add(dependency);
        if (imports.size > 32) throw exhausted("Browser graphs support 32 modules");
      }
    }
    for (const [path, file] of this.files) {
      if (!imports.has(path)) paths.push(file?.directory === true ? `${path}/` : path);
    }
    if (paths.length > 256) throw exhausted("Browser graphs support 256 input paths");
    return JSON.parse(wasm.evaluate(modules["struo.star"] ?? "", paths, JSON.stringify(modules), JSON.stringify(declarations), JSON.stringify(tokens)));
  }

  async digest(path) {
    if (!this.digests.has(path)) {
      this.digests.set(path, this.read(path, this.limit).then(value =>
        validDigest(value) ? value : this.remote.putBlob(value, { signal: this.signal })));
    }
    return this.digests.get(path);
  }
}

const attributes = new Map([
  ["genrule", ["cmd", "cmd_bash", "outs", "env", "shell"]], ["alias", ["actual"]], ["filegroup", []],
]);

function dependencies({ kind, name, srcs = [], attrs = {}, ...extra }, files) {
  const allowed = attributes.get(kind);
  if (!allowed) throw new BuildError(`Unknown target kind: ${kind}`, {
    code: "unknown_target_kind", target: name, repairs: [`Use one of ${[...attributes.keys()].join(", ")}`],
  });
  const [unsupported] = [...Object.keys(extra), ...Object.keys(attrs).filter(key => !allowed.includes(key))];
  if (unsupported) throw new BuildError(`${name}: unsupported attribute ${unsupported}`, { target: name, attribute: unsupported });
  if (kind === "alias") {
    if (!attrs.actual?.startsWith("./")) throw new BuildError(`${name}: expected ./target`, { target: name, attribute: "actual" });
    return [attrs.actual.slice(2)];
  }
  if (kind === "genrule" && (!Array.isArray(attrs.outs) || !attrs.outs.length || attrs.outs.some(path =>
    typeof path !== "string" || path.includes("\\") || path.split("/").some(part => !part || part === "." || part === "..")))) {
    throw new BuildError(`${name}: expected relative output paths`, { target: name, attribute: "outs" });
  }
  if (!Array.isArray(srcs) || srcs.some(path => typeof path !== "string")) throw new BuildError(`${name}: expected a list of sources`, { target: name, attribute: "srcs" });
  for (const path of srcs) {
    if (!path.startsWith("./") && (!files.has(path) || files.get(path)?.directory)) {
      throw new BuildError(`${name}: missing input file ${path}`, { target: name, attribute: "srcs" });
    }
  }
  return [...new Set(srcs.filter(path => path.startsWith("./")).map(path => path.slice(2)))];
}

async function analyze(wasm, declarations, targets, config, files) {
  const byName = new Map();
  for (const target of declarations) {
    const { name } = target;
    if (typeof name !== "string" || !/^[\w][\w.-]*$/.test(name) || byName.has(name)) {
      throw new BuildError(`Invalid or duplicate root target: ${name}`, { target: name, attribute: "name" });
    }
    byName.set(name, target);
  }
  const requested = targets.length ? [...new Set(targets)] : [...byName.keys()];
  const selected = new Set(requested), nodes = [];
  for (const name of selected) {
    if (!byName.has(name)) throw new BuildError(`Unknown target: ${name}`, {
      code: "unknown_target", target: name, repairs: [...byName.keys()].slice(0, 5).map(id => `Use targets: [${JSON.stringify(id)}]`),
    });
    const deps = dependencies(byName.get(name), files);
    nodes.push([name, deps]);
    for (const dep of deps) selected.add(dep);
  }
  const ordered = [];
  await wasm.schedule(JSON.stringify(nodes), i => { ordered.push(byName.get(nodes[i][0])); return 0; });
  const platform = { os: config.os, arch: config.arch, host_os: "browser" };
  let analyzed;
  try { analyzed = JSON.parse(wasm.analyze(JSON.stringify({ targets: ordered, platform }))); }
  catch (error) { throw diagnostic(error, ordered.length === 1 ? ordered[0].name : null); }
  const results = new Map(analyzed.map(result => [result.name, { ...result, kind: byName.get(result.name).kind }]));
  return { requested, nodes, results };
}

async function execute({ name: target, actions, files, kind }, snapshot, emit, logs, timeoutMs) {
  const { remote, signal } = snapshot;
  const started = performance.now();
  emit({ type: "targetStarted", target });
  let cached = actions.length > 0, actionDigest = null, succeeded = false;
  try {
    for (const action of actions) {
      const start = performance.now();
      const inputs = Object.create(null);
      for (const path of action.inputs) inputs[path] = await snapshot.digest(path);
      const { argv, env, outputs } = action;
      const run = await remote.run({ argv, env, inputs, outputs, timeoutMs }, { signal });
      const { exitCode } = run.result;
      cached &&= run.cached;
      actionDigest = run.actionDigest.hash;
      if (logs) {
        for (const stream of ["stdout", "stderr"]) {
          const digest = run.result[stream];
          if (digest?.sizeBytes && digest.sizeBytes <= snapshot.limit) {
            const bytes = await remote.getBlob(digest, { signal });
            emit({ type: "log", stream, text: new TextDecoder().decode(bytes) });
          }
        }
      }
      const missing = outputs.find(path => !Object.hasOwn(run.result.outputs, path));
      emit({ type: "actionFinished", target, name: action.display_name, cached: run.cached, exitCode,
        succeeded: exitCode === 0 && !missing, durationMs: performance.now() - start });
      if (exitCode || missing) throw new BuildError(exitCode ? `${target} exited ${exitCode}` : `${target} did not produce ${missing}`, { target, kind: "buildFailed" });
      for (const path of outputs) snapshot.digests.set(path, run.result.outputs[path]);
    }
    const outputs = Object.create(null);
    for (const path of files) outputs[path] = await snapshot.digest(path);
    succeeded = true;
    return { kind, cached, actionDigest, outputs };
  } finally {
    if (!signal.aborted) emit({ type: "targetFinished", target, succeeded, cached: succeeded && cached, durationMs: performance.now() - started });
  }
}
