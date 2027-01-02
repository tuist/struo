# JavaScript SDK

The `@tuist/struo` package lets a Node.js program use the same cache as the command line, build graphs, and run commands on an execution provider.

It also works in web pages, where it can do less. See [JavaScript SDK in the browser](/guide/sdk/javascript/browser).

## Installation

Install the package from npm:

```sh
npm install @tuist/struo
```

The package requires Node.js 18 or later and includes prebuilt native Struo
libraries for supported platforms. Set `STRUO_LIBRARY_PATH` when you need to
load a custom `libstruo` build. The examples use ES modules, so save them in a `.mjs` file. In a
CommonJS file, write `const { Cache } = require("@tuist/struo")`.

## Quick start

Store a first blob in the default local cache and read it back:

```js
import { Cache } from "@tuist/struo";

const cache = new Cache();
const digest = await cache.putBlob("hello");
const bytes = await cache.getBlob(digest);

console.log(bytes.toString());
```

### Open a cache

| API | Use |
| --- | --- |
| `new Cache()` | Opens the [default local cache](/reference/sdk#choose-a-cache). |
| `new Cache({ localCacheRoot })` | Opens an isolated local cache at a caller-owned root. |
| `new Cache({ workspaceRoot })` | Opens the cache the command line uses for this workspace. |
| `new Cache({ infrastructure })` | Opens the cache your program [describes](#set-infrastructure-at-run-time), alone or with either option above. |
| `cache.version()` | Returns the Struo version the package was built with. It doesn't return a promise. |

### Set infrastructure at run time

Pass `infrastructure` to choose the shared cache and the execution provider in your program, and to
supply their credentials. The last line builds a [graph](#build-a-graph) there:

```js
const cache = new Cache({
  infrastructure: {
    providers: {
      farm: {
        kind: "reapi",
        url: "grpcs://build.example.com",
        platform: { OSFamily: "linux" },
        auth: { kind: "bearer", token_env: "FARM_TOKEN" },
      },
    },
    cache: "farm",
    execution: "farm",
    credentials: { FARM_TOKEN: token },
  },
});

const result = await graph.build({ cache, remote: true });
```

It overrides what a workspace declares, for this cache and for the builds and commands that use it. See
[infrastructure at run time](/reference/sdk#infrastructure-at-run-time) for the fields.

## Blobs

A blob is any data you store, such as a file or a log. Storing it returns a digest,
a fingerprint of the content, which you use to read it back. Bytes can be a `Buffer`,
`Uint8Array`, or string; strings are stored as UTF-8. `digest()` is synchronous;
storage methods return promises.

| API | Use |
| --- | --- |
| `digest(bytes)` | Synchronously returns the content digest for bytes without writing them to the cache. |
| `putBlob(bytes)` | Stores bytes and resolves to their content digest. |
| `putFile(path)` | Stores a file without loading its complete contents into JavaScript memory. |
| `getBlob(digest)` | Resolves to the bytes for a digest as a `Buffer`. |
| `getBlobToFile(digest, path)` | Writes a blob to a file and resolves to its byte count. |
| `hasBlob(digest)` | Resolves to whether a blob exists. |
| `putTree(path)` | Stores a file or directory and resolves to the digest a command's input takes. |
| `getTree(digest, path)` | Restores a stored file or directory, such as a command's output. |

Prefer `putFile` and `getBlobToFile` for logs, archives, compiler outputs, and
other payloads whose size is not tightly bounded.

## Action keys and results

An action key identifies one piece of work by everything that affects its result.
`ActionKey` builds one from labeled inputs. Add the inputs in the same order every
time, because the order is part of the key:

```js
import { ActionKey } from "@tuist/struo";

const source = await cache.putFile("inputs/source");
const actionDigest = new ActionKey("example.compile")
  .addBytes("tool", "compiler")
  .addDigest("source", source)
  .digest();
```

Store and read the result of an action you ran yourself:

```js
const stdout = await cache.putBlob("compiled");
await cache.putActionResult({ exitCode: 0, stdout }, actionDigest);
const cached = await cache.getActionResult(actionDigest);
if (cached) console.log((await cache.getBlob(cached.stdout)).toString());
```

| API | Use |
| --- | --- |
| `putActionResult(result, actionDigest)` | Stores a cached result for an action digest. |
| `getActionResult(actionDigest)` | Resolves to a cached result, or `null` when none exists. |
| `forgetAction(actionDigest)` | Removes one cached action result and resolves to whether one existed. Referenced blobs are left intact. |
| `stats()` | Resolves to local cache statistics. |
| `collectGarbage({ maxBytes })` | Removes the least recently used local entries until the cache fits in `maxBytes`. Entries used within the last hour stay. |

## Build a graph

Describe a [graph](/reference/sdk#graphs-in-a-program) with the kinds and arguments you would write in
`struo.star`, and build it on this machine:

```js
import { readFile } from "node:fs/promises";
import { Graph } from "@tuist/struo";

const graph = new Graph("/srv/jobs/42")
  .target("genrule", "words", {
    srcs: ["words.txt"],
    outs: ["sorted.txt"],
    cmd: "sort $< > $@",
  })
  .target("genrule", "count", {
    srcs: ["./words"],
    outs: ["count.txt"],
    cmd: "wc -l < $< > $@",
  });

const { targets } = await graph.build();
for (const path of Object.keys(targets.count.outputs)) {
  console.log(await readFile(`/srv/jobs/42/${path}`, "utf8"));
}
```

`Graph.fromWorkspace(root)` uses the graph the command line loads in a directory instead. `build` takes
these options:

| Option | Use |
| --- | --- |
| `targets` | Names what to build, with its dependencies. By default, every target you added. A workspace needs at least one name. |
| `remote` | `true` uses the [execution provider](/reference/sdk#where-commands-run) the cache's infrastructure or the workspace chooses, a string uses the infrastructure of that name, and an object describes a provider. By default, commands run on this machine. |
| `cache` | Uses this `Cache` instead of the one the directory configures. |
| `config` | Sets build settings, such as `{ os: "linux" }`, as `--config` does. |
| `memoryLimit` | Reserves this many bytes of [memory](/reference/sdk#memory-for-builds) for the build. |
| `onEvent` | Calls a function with [progress](#follow-progress). |
| `signal` | Stops the build when this `AbortSignal` aborts. |

The result has the requested `targets` by name. Each has its `kind`, whether it was `cached`, its
`actionDigest`, and its `outputs`: paths relative to the graph's directory, with the digest `getTree`
restores each from, or `null` when that isn't known.

### Build from a file snapshot

This needs an SDK released after Struo 4.13.1.

In Node.js, `Graph.fromWorkspace(path)` accepts a directory or its `struo.star` file.
Use `Graph.fromStarlark(source, files)` for inline source. Put the modules it loads and
the build inputs in `files`. Omit `files` for a self-contained manifest.

In Node.js, `Graph.fromFiles` takes workspace-relative paths instead of a directory. With a
`struo.star` entry, it loads that workspace and you name the targets to build. Without one, add
targets yourself:

```js
const cache = new Cache();
const graph = Graph.fromFiles({ "words.txt": "pear\nfig\n" })
  .target("genrule", "words", { srcs: ["words.txt"], outs: ["sorted.txt"], cmd: "sort $< > $@" });
const { targets } = await graph.build({ cache });
const [digest] = Object.values(targets.words.outputs);
await cache.getTree(digest, "sorted.txt");
```

Each entry can be UTF-8 text, a `Uint8Array` (including `Buffer`), `{ digest: hex }` for a BLAKE3
blob in the cache, `{ directory: true }` for an empty directory, or `{ base64: encoded }` with
optional `executable: true`.

Pass a cache explicitly. Struo removes its private working directory after the build, so use output
digests to restore files. Only build trusted snapshots: their commands can run on your machine.

### Follow progress

Pass `onEvent` to receive events as objects:

```js
await graph.build({
  remote: true,
  onEvent: (event) => {
    if (event.type === "targetFinished") console.log(event.target, event.cached);
    if (event.type === "log") process.stdout.write(event.text);
  },
});
```

| `type` | Other properties |
| --- | --- |
| `planned` | `count` more targets are going to be built. |
| `targetStarted` | `target` |
| `actionFinished` | `target`, `name`, `succeeded`, `cached`, `exitCode`, `durationMs` |
| `targetFinished` | `target`, `succeeded`, `cached`, `durationMs` |
| `log` | `stream`, which is `stdout` or `stderr`, and `text`. Commands that run at the same time share one log. |
| `dropped` | `count` events were lost because they came faster than you read them. |

The build [stops](/reference/sdk#stop-a-build) when the function throws, or when `signal` aborts.

## Run a command

`Compute` runs one command on an execution provider and caches its result. The command receives only the
inputs you pass by digest and returns only the outputs you declare.

By default, `make` runs at the action root, so it needs both `Makefile` and `src/`
there. Configure an execution provider with Make and your compiler on the worker.
Run this example from the workspace root. The `app` rule must write `out/app`.

```js
import { Cache, Compute } from "@tuist/struo";

const cache = new Cache({ workspaceRoot: "." });

const run = await new Compute().run(cache, {
  argv: ["make", "-j8", "app"],
  env: { PATH: "/usr/local/bin:/usr/bin:/bin" },
  inputs: {
    Makefile: await cache.putTree("Makefile"),
    src: await cache.putTree("src"),
  },
  outputs: ["out/app"],
  timeoutMs: 10 * 60 * 1000,
});
if (run.result.exitCode === 0) {
  await cache.getTree(run.result.outputs["out/app"], "app");
}
```

Without options, `Compute` uses the execution provider of the cache's infrastructure or workspace.
`new Compute({ provider: "farm" })` uses another infrastructure from either, and `new Compute({ pool })`
takes providers in order of preference. `stateRoot` keeps cleanup records for remote sandboxes in a
directory of your choice.

| Property of the command | Use |
| --- | --- |
| `env`, `cwd` | Environment variables, and the directory to run in. |
| `inputs` | An object of paths to digests from `putTree`. |
| `outputs` | Files and directories the command produces. |
| `timeoutMs` | Milliseconds after which the command is stopped. |
| `cpus`, `memoryBytes`, `platform` | What the command needs. See [how a command is placed](/reference/sdk#how-a-single-command-is-placed). |
| `acceptUndeclaredSize` | Also uses providers that don't say how large their machines are. |
| `cachePolicy` | `readWrite` by default, `writeOnly`, or `off`. |

Pass `{ signal }` as the last argument of `run` to stop the command with an `AbortSignal`.

## Handle errors

Failures reject with `StruoError`. In Node.js, react to its [`kind`](/reference/sdk#error-kinds):

```js
try {
  await graph.build({ remote: true });
} catch (error) {
  if (error.kind !== "unavailable") throw error;
  await graph.build();
}
```

A graph that can't be built rejects with a `BuildError`, a kind of `StruoError`. It also has the `target`
at fault, when Struo knows it. For a mistake in the graph, its `code`, `attribute`, and `repairs` say what
to change.

A missing action result is `null`, not an error. A wrong argument, such as a path that isn't a string,
throws `TypeError`. TypeScript declarations ship with the package.

## Read next

- [SDK reference](/reference/sdk): look up cache locations, memory limits, and error kinds.
- [Graph](/guide/graph/): learn what targets are and which kinds exist.
- [Remote cache](/guide/infrastructure/): set up a shared cache or an execution provider.
