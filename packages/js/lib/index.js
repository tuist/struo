"use strict";

const fs = require("node:fs");
const path = require("node:path");
const koffi = require("koffi");

class StruoError extends Error {
  constructor(message, kind = "other") {
    super(message);
    this.name = "StruoError";
    this.kind = kind;
  }
}

/** A graph that could not be built, with the target at fault when it is known. */
class BuildError extends StruoError {
  constructor({ kind, message, code, target, attribute, repairs }) {
    super(message, camelCase(kind));
    this.name = "BuildError";
    this.code = code;
    this.target = target;
    this.attribute = attribute;
    this.repairs = repairs;
  }
}

const native = loadNative();
const DIGEST_PATTERN = /^[0-9a-f]{64}$/;

class Cache {
  constructor(options = {}) {
    if (options == null || typeof options !== "object" || Array.isArray(options)) {
      throw new TypeError("Cache options must be an object");
    }
    const { localCacheRoot, workspaceRoot, infrastructure } = options;
    if (localCacheRoot != null && workspaceRoot != null) {
      throw new TypeError("localCacheRoot and workspaceRoot cannot be used together");
    }
    if (localCacheRoot != null && typeof localCacheRoot !== "string") {
      throw new TypeError("localCacheRoot must be a string");
    }
    if (workspaceRoot != null && typeof workspaceRoot !== "string") {
      throw new TypeError("workspaceRoot must be a string");
    }
    if (infrastructure != null && (typeof infrastructure !== "object" || Array.isArray(infrastructure))) {
      throw new TypeError("infrastructure must be an object");
    }
    // Not enumerable, so printing or serializing a cache leaves out credentials.
    Object.defineProperty(this, "selection", {
      value: {
        ...(localCacheRoot == null ? {} : { local_cache_root: localCacheRoot }),
        ...(workspaceRoot == null ? {} : { workspace_root: workspaceRoot }),
        ...(infrastructure == null ? {} : { infrastructure }),
      },
    });
  }

  version() {
    return native.struo_version() || "";
  }

  digest(bytes) {
    const buffer = toBuffer(bytes, "Cache#digest bytes");
    return decodeStringResponse(native.struo_digest_bytes(buffer, buffer.length));
  }

  async putBlob(bytes) {
    const buffer = toBuffer(bytes, "Cache#putBlob bytes");
    return requestAsync(
      native.struo_cache_put_blob_json,
      { ...this.selection, bytes: Array.from(buffer) },
    );
  }

  async putFile(filePath) {
    validatePath(filePath, "filePath");
    return requestAsync(native.struo_cache_put_file_json, {
      ...this.selection,
      path: filePath,
    });
  }

  async putTree(treePath) {
    validatePath(treePath, "treePath");
    return requestAsync(native.struo_cache_put_tree_json, {
      ...this.selection,
      path: treePath,
    });
  }

  async getTree(digest, treePath) {
    validateDigest(digest, "digest");
    validatePath(treePath, "treePath");
    return requestAsync(native.struo_cache_get_tree_json, {
      ...this.selection,
      digest,
      path: treePath,
    });
  }

  async getBlob(digest) {
    validateDigest(digest, "digest");
    const response = await requestAsync(native.struo_cache_get_blob_json, {
      ...this.selection,
      digest,
    });
    return Buffer.from(response.bytes);
  }

  async getBlobToFile(digest, filePath) {
    validateDigest(digest, "digest");
    validatePath(filePath, "filePath");
    return requestAsync(native.struo_cache_get_blob_to_file_json, {
      ...this.selection,
      digest,
      path: filePath,
    });
  }

  async hasBlob(digest) {
    validateDigest(digest, "digest");
    return requestAsync(native.struo_cache_has_blob_json, {
      ...this.selection,
      digest,
    });
  }

  async putActionResult(result, actionDigest) {
    validateDigest(actionDigest, "actionDigest");
    return requestAsync(
      native.struo_cache_put_action_result_json,
      {
        ...this.selection,
        action_digest: actionDigest,
        result: actionResultToNative(result),
      },
    );
  }

  async getActionResult(actionDigest) {
    validateDigest(actionDigest, "actionDigest");
    const result = await requestAsync(
      native.struo_cache_get_action_result_json,
      { ...this.selection, action_digest: actionDigest },
    );
    return result === null ? null : actionResultFromNative(result);
  }

  async forgetAction(actionDigest) {
    validateDigest(actionDigest, "actionDigest");
    return requestAsync(
      native.struo_cache_forget_action_json,
      { ...this.selection, action_digest: actionDigest },
    );
  }

  async stats() {
    const stats = await requestAsync(native.struo_cache_stats_json, this.selection);
    return {
      blobCount: stats.blob_count,
      blobBytes: stats.blob_bytes,
      actionCount: stats.action_count,
      actionBytes: stats.action_bytes,
    };
  }

  async collectGarbage({ maxBytes } = {}) {
    if (!Number.isSafeInteger(maxBytes) || maxBytes < 0) {
      throw new TypeError("maxBytes must be a non-negative integer");
    }
    const report = await requestAsync(native.struo_cache_collect_garbage_json, {
      ...this.selection,
      max_bytes: maxBytes,
    });
    return {
      bytesBefore: report.bytes_before,
      bytesAfter: report.bytes_after,
      removed: report.removed,
    };
  }
}

const CACHE_POLICIES = {
  readWrite: "read_write",
  writeOnly: "write_only",
  off: "off",
};

class Compute {
  constructor(options = {}) {
    if (options == null || typeof options !== "object" || Array.isArray(options)) {
      throw new TypeError("Compute options must be an object");
    }
    const { provider, pool, stateRoot } = options;
    if (provider != null && typeof provider !== "string") {
      throw new TypeError("provider must be a string");
    }
    if (pool != null && !Array.isArray(pool)) {
      throw new TypeError("pool must be an array of execution providers");
    }
    if (stateRoot != null && typeof stateRoot !== "string") {
      throw new TypeError("stateRoot must be a string");
    }
    this.options = {
      ...(provider == null ? {} : { provider }),
      ...(pool == null ? {} : { pool }),
      ...(stateRoot == null ? {} : { state_root: stateRoot }),
    };
  }

  async run(cache, action, { signal } = {}) {
    if (!(cache instanceof Cache)) {
      throw new TypeError("Compute#run needs a Cache");
    }
    signal?.throwIfAborted();
    const { operation } = await requestAsync(native.struo_compute_submit_json, {
      ...cache.selection,
      ...this.options,
      action: actionToNative(action),
    });
    const state = await finished(operation, signal);
    if (state.state === "cancelled") {
      throw new StruoError("the command was cancelled", "cancelled");
    }
    return {
      actionDigest: state.action_digest,
      placement: state.placement,
      cached: state.cached,
      result: actionResultFromNative(state.result),
    };
  }
}

const BUILD_OPTIONS = "targets, remote, cache, config, memoryLimit, onEvent, and signal";

class Graph {
  constructor(root) {
    validatePath(root, "root");
    this.root = path.resolve(root);
    this.targets = [];
  }

  static fromWorkspace(root) {
    const graph = new Graph(root);
    graph.targets = null;
    return graph;
  }

  static fromStarlark(source, files = {}) {
    if (typeof source !== "string") throw new TypeError("expected Starlark source text");
    if (Object.hasOwn(files, "struo.star")) throw new TypeError("supply struo.star only once");
    return Graph.fromFiles({ ...files, "struo.star": source });
  }

  static fromFiles(files) {
    if (files == null || typeof files !== "object" || Array.isArray(files)) {
      throw new TypeError("files must be an object mapping paths to files");
    }
    const graph = Object.create(Graph.prototype);
    graph.hosted = {
      version: 1,
      files: Object.fromEntries(Object.entries(files).map(([name, file]) => [
        name,
        file instanceof Uint8Array ? { base64: Buffer.from(file).toString("base64") } : structuredClone(file),
      ])),
    };
    graph.targets = Object.hasOwn(graph.hosted.files, "struo.star") ? null : [];
    return graph;
  }

  target(kind, name, args = {}) {
    if (this.targets === null) {
      throw new TypeError("the targets of a workspace are declared in its struo.star");
    }
    if (typeof kind !== "string" || typeof name !== "string") {
      throw new TypeError("a target needs a kind and a name, both strings");
    }
    this.targets.push({ ...args, kind, name });
    return this;
  }

  async build(options = {}) {
    const { targets = [], remote = false, cache, config = {}, memoryLimit, onEvent, signal, ...unknown } = options;
    const [name] = Object.keys(unknown);
    if (name !== undefined) {
      throw new TypeError(`Graph#build has no option \`${name}\`; it takes ${BUILD_OPTIONS}`);
    }
    if (cache != null && !(cache instanceof Cache)) {
      throw new TypeError("cache must be a Cache");
    }
    if (this.hosted && cache == null) {
      throw new TypeError("a hosted graph requires a Cache");
    }
    signal?.throwIfAborted();
    const { operation } = await requestAsync(native.struo_build_submit_json, {
      ...cache?.selection,
      build: {
        root: this.root,
        hosted: this.hosted,
        targets: this.targets,
        select: targets,
        remote,
        config: Object.fromEntries(
          Object.entries(config).map(([key, value]) => [key, String(value)]),
        ),
        memory_limit: memoryLimit ?? null,
      },
    });
    const state = await finished(operation, signal, onEvent);
    if (state.state === "failed") {
      throw new BuildError(state.failure);
    }
    if (state.state === "cancelled") {
      throw new StruoError("the build was cancelled", "cancelled");
    }
    return {
      targets: Object.fromEntries(
        state.targets.map(({ target, kind, cached, action_digest, outputs }) => [
          target,
          { kind, cached, actionDigest: action_digest, outputs },
        ]),
      ),
    };
  }
}

function camelCase(name) {
  return name.replace(/_(.)/g, (_, letter) => letter.toUpperCase());
}

function eventFromNative({ event, exit_code, duration_ms, ...fields }) {
  return {
    type: camelCase(event),
    ...fields,
    ...(exit_code === undefined ? {} : { exitCode: exit_code }),
    ...(duration_ms === undefined ? {} : { durationMs: duration_ms }),
  };
}

const MAX_POLL_MS = 100;

/**
 * Polls without waiting in the native library, because a wait there would hold
 * one of the few threads Node shares with file and DNS work.
 */
async function finished(operation, signal, onEvent) {
  const cancel = () => decodeRequest(native.struo_operation_cancel_json, { operation });
  for (let delay = 2; ; delay = Math.min(delay * 2, MAX_POLL_MS)) {
    if (signal?.aborted) {
      cancel();
      throw signal.reason;
    }
    const state = decodeRequest(native.struo_operation_wait_json, {
      operation,
      timeout_ms: 0,
    });
    const running = state.state === "running";
    if (onEvent && state.events) {
      try {
        for (const event of state.events) {
          onEvent(eventFromNative(event));
        }
      } catch (error) {
        if (running) {
          cancel();
        }
        throw error;
      }
      delay = 2;
    }
    if (!running) {
      return state;
    }
    await pause(delay, signal);
  }
}

function pause(milliseconds, signal) {
  return new Promise((resolve) => {
    const done = () => {
      clearTimeout(timer);
      signal?.removeEventListener("abort", done);
      resolve();
    };
    const timer = setTimeout(done, milliseconds);
    signal?.addEventListener("abort", done, { once: true });
  });
}

function actionToNative(action) {
  if (action == null || typeof action !== "object") {
    throw new TypeError("action must be an object");
  }
  const { argv, cachePolicy } = action;
  if (!Array.isArray(argv) || argv.length === 0 || argv.some((arg) => typeof arg !== "string")) {
    throw new TypeError("action.argv must be a non-empty array of strings");
  }
  if (cachePolicy != null && !(cachePolicy in CACHE_POLICIES)) {
    throw new TypeError("action.cachePolicy must be readWrite, writeOnly, or off");
  }
  for (const [inputPath, inputDigest] of Object.entries(action.inputs ?? {})) {
    validateDigest(inputDigest, `action.inputs[${JSON.stringify(inputPath)}]`);
  }
  return {
    argv,
    env: action.env ?? {},
    cwd: action.cwd ?? null,
    inputs: action.inputs ?? {},
    outputs: action.outputs ?? [],
    cpus: action.cpus ?? null,
    memory_bytes: action.memoryBytes ?? null,
    timeout_ms: action.timeoutMs ?? null,
    platform: action.platform ?? null,
    cache_policy: CACHE_POLICIES[cachePolicy ?? "readWrite"],
    accept_undeclared_size: action.acceptUndeclaredSize ?? false,
  };
}

class ActionKey {
  constructor(namespace) {
    if (typeof namespace !== "string") {
      throw new TypeError("ActionKey namespace must be a string");
    }
    this.namespace = namespace;
    this.inputs = [];
  }

  addBytes(label, bytes) {
    validateLabel(label);
    const buffer = toBuffer(bytes, "ActionKey#addBytes bytes");
    this.inputs.push({ kind: "bytes", label, bytes: Array.from(buffer) });
    return this;
  }

  addDigest(label, digest) {
    validateLabel(label);
    validateDigest(digest, "digest");
    this.inputs.push({ kind: "digest", label, digest });
    return this;
  }

  digest() {
    return decodeRequest(native.struo_action_key_json, {
      namespace: this.namespace,
      inputs: this.inputs,
    });
  }
}

function digest(bytes) {
  return new Cache().digest(bytes);
}

function decodeStringResponse(pointer) {
  return decodeResponse(pointer);
}

function decodeRequest(fn, request) {
  const pointer = fn(JSON.stringify(request));
  return decodeResponse(pointer);
}

/** Runs a native call on a worker thread, so it does not block the event loop. */
function requestAsync(fn, request) {
  return new Promise((resolve, reject) => {
    fn.async(JSON.stringify(request), (error, pointer) => {
      if (error) {
        reject(error);
        return;
      }
      try {
        resolve(decodeResponse(pointer));
      } catch (decodeError) {
        reject(decodeError);
      }
    });
  });
}

function decodeResponse(pointer) {
  if (pointer == null) {
    throw new StruoError("native Struo function returned null");
  }
  let response;
  try {
    response = JSON.parse(pointer);
  } catch (error) {
    throw new StruoError(
      `native Struo response must be valid JavaScript Object Notation: ${error.message}`,
    );
  }
  if (response.status === "ok") {
    return response.value;
  }
  throw new StruoError(response.message, camelCase(response.kind));
}

function actionResultToNative(result) {
  return {
    exit_code: result.exitCode,
    stdout: result.stdout ?? null,
    stderr: result.stderr ?? null,
    outputs: result.outputs ?? {},
  };
}

function actionResultFromNative(result) {
  return {
    exitCode: result.exit_code,
    stdout: result.stdout ?? null,
    stderr: result.stderr ?? null,
    outputs: result.outputs ?? {},
  };
}

function validateDigest(value, name) {
  if (typeof value !== "string" || !DIGEST_PATTERN.test(value)) {
    throw new StruoError(`${name} must be a lowercase BLAKE3 hex digest`, "invalidDigest");
  }
}

function validateLabel(value) {
  if (typeof value !== "string") {
    throw new TypeError("ActionKey input label must be a string");
  }
}

function validatePath(value, name) {
  if (typeof value !== "string" || value.length === 0) {
    throw new TypeError(`${name} must be a non-empty string`);
  }
}

function toBuffer(bytes, name) {
  if (Buffer.isBuffer(bytes)) {
    return bytes;
  }
  if (bytes instanceof Uint8Array) {
    return Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  }
  if (typeof bytes === "string") {
    return Buffer.from(bytes, "utf8");
  }
  throw new TypeError(`${name} must be a Buffer, Uint8Array, or string`);
}

function loadNative() {
  const library = koffi.load(resolveLibraryPath());
  const struoStringFree = library.func("void struo_string_free(void *value)");
  const struoString = koffi.disposable("StruoString", "str", struoStringFree);

  return {
    struo_version: library.func("struo_version", struoString, []),
    struo_digest_bytes: library.func("struo_digest_bytes", struoString, [
      "const void *",
      "size_t",
    ]),
    struo_action_key_json: library.func("struo_action_key_json", struoString, [
      "str",
    ]),
    struo_cache_put_blob_json: library.func(
      "struo_cache_put_blob_json",
      struoString,
      ["str"],
    ),
    struo_cache_put_file_json: library.func(
      "struo_cache_put_file_json",
      struoString,
      ["str"],
    ),
    struo_cache_get_blob_json: library.func(
      "struo_cache_get_blob_json",
      struoString,
      ["str"],
    ),
    struo_cache_get_blob_to_file_json: library.func(
      "struo_cache_get_blob_to_file_json",
      struoString,
      ["str"],
    ),
    struo_cache_has_blob_json: library.func(
      "struo_cache_has_blob_json",
      struoString,
      ["str"],
    ),
    struo_cache_put_action_result_json: library.func(
      "struo_cache_put_action_result_json",
      struoString,
      ["str"],
    ),
    struo_cache_get_action_result_json: library.func(
      "struo_cache_get_action_result_json",
      struoString,
      ["str"],
    ),
    struo_cache_forget_action_json: library.func(
      "struo_cache_forget_action_json",
      struoString,
      ["str"],
    ),
    struo_cache_stats_json: library.func("struo_cache_stats_json", struoString, [
      "str",
    ]),
    struo_cache_collect_garbage_json: library.func(
      "struo_cache_collect_garbage_json",
      struoString,
      ["str"],
    ),
    struo_cache_put_tree_json: library.func(
      "struo_cache_put_tree_json",
      struoString,
      ["str"],
    ),
    struo_cache_get_tree_json: library.func(
      "struo_cache_get_tree_json",
      struoString,
      ["str"],
    ),
    struo_compute_submit_json: library.func(
      "struo_compute_submit_json",
      struoString,
      ["str"],
    ),
    struo_build_submit_json: library.func(
      "struo_build_submit_json",
      struoString,
      ["str"],
    ),
    struo_operation_wait_json: library.func(
      "struo_operation_wait_json",
      struoString,
      ["str"],
    ),
    struo_operation_cancel_json: library.func(
      "struo_operation_cancel_json",
      struoString,
      ["str"],
    ),
  };
}

function resolveLibraryPath() {
  if (process.env.STRUO_LIBRARY_PATH) {
    return process.env.STRUO_LIBRARY_PATH;
  }

  const candidate = path.join(
    __dirname,
    "..",
    "prebuilds",
    `${process.platform}-${process.arch}`,
    libraryName(),
  );
  if (fs.existsSync(candidate)) {
    return candidate;
  }

  throw new StruoError(
    `missing native Struo library for ${process.platform}-${process.arch}; ` +
      "set STRUO_LIBRARY_PATH or install a package that includes this platform",
  );
}

function libraryName() {
  switch (process.platform) {
    case "darwin":
      return "libstruo.dylib";
    case "win32":
      return "struo.dll";
    default:
      return "libstruo.so";
  }
}

module.exports = {
  ActionKey,
  BuildError,
  Cache,
  Compute,
  Graph,
  StruoError,
  digest,
};
