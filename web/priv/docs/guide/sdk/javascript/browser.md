# JavaScript SDK in the browser

With the [JavaScript SDK](/guide/sdk/javascript), a web page can keep results in the browser, so it doesn't repeat slow work. A page can't start programs or read a project's files. It hands work to something that can run it: a [remote service](#remote-execution-in-the-browser), [another tab](#across-tabs), or a [CI pipeline](#gitlab-pipelines). To [build a graph](#build-a-graph-in-the-browser), give it the files and a remote service.

Install `@tuist/struo` [from npm](/guide/sdk/javascript#installation) as for Node.js.

## Browser cache

Import the browser entry point and await Wasm initialization before creating
a cache or computing digests:

```js
import { init, Cache, ActionKey } from "@tuist/struo/browser";

await init();
const cache = new Cache({ databaseName: "blog-demo" });
const input = await cache.putBlob("hello");
const key = new ActionKey("demo").addDigest("input", input);
await cache.putActionResult({ exitCode: 0, stdout: input }, key.digest());

const result = await cache.getActionResult(key.digest());
const bytes = await cache.getBlob(result.stdout);
console.log(new TextDecoder().decode(bytes));
console.log(await cache.stats());

key.free();
await cache.close();
```

Bundlers that support browser builds also select this entry point for
`@tuist/struo`. The cache lives in the browser's IndexedDB storage. Digests and
action keys match the ones the Node.js library computes.

Serve the Wasm asset alongside its JavaScript module. `init()` fetches the
asset relative to that module. If your bundler relocates it, pass
`init({ module_or_path: wasmUrl })`. Your content security policy must allow
Wasm compilation, for example with `script-src 'self' 'wasm-unsafe-eval'`.

After initialization, `digest()` and action-key construction are synchronous.
Storage methods resolve after their IndexedDB transactions commit. `getBlob()`
returns a `Uint8Array` and verifies its content digest. A missing blob rejects
with `StruoError`; a missing action returns `null`. Action records may
reference blobs that are not present, so check or retrieve their blobs before
treating a record as a usable cache hit.

The default database name is `struo`. Same-origin tabs share a cache when they
use the same name; separate names isolate demonstrations. `close()` releases
this instance's connection and keeps its data. `clear()` removes blobs and
actions in that database, including data used by other tabs. `forgetAction()`
removes only the action record.

Browser caches differ from the Node.js cache:

- They accept `databaseName` rather than `localCacheRoot`, `workspaceRoot`, or `infrastructure`,
  and have no remote providers, no `collectGarbage`, and none of the methods that take a path.
- Blob operations hold the complete payload in memory, so keep payloads small.
- Call `free()` when finished with an `ActionKey` to release its Wasm hash
  state.
- Statistics count unique blob records, uncompressed payload bytes, action
  records, and their UTF-8 JSON bytes, excluding IndexedDB overhead.
- Browsers may evict data; quota and permission failures reject with
  `StruoError`. Keep another copy of data you cannot regenerate, and request
  persistent storage with `navigator.storage.persist()` if needed.

## Remote execution in the browser

The `@tuist/struo/browser/compute` entry point runs actions on a
[Bazel Remote APIs](/guide/infrastructure/reapi) service over gRPC-web, through
a gRPC-web proxy when needed. It uploads the inputs the
service lacks, returns a cached result when the service has one, and
otherwise executes the action:

```js
import { Compute } from "@tuist/struo/browser/compute";

const compute = new Compute({
  url: "https://reapi.example.com",
  headers: { authorization: `Bearer ${token}` },
});
const run = await compute.run({
  argv: ["sort", "input.txt", "-o", "sorted.txt"],
  inputs: { "input.txt": "pears\napples\n" },
  outputs: ["sorted.txt"],
  platform: { OSFamily: "linux" },
});
const sorted = await compute.getBlob(run.result.outputs["sorted.txt"]);
```

Digests use SHA-256 and look like `{ hash, sizeBytes }`, as the Remote
Execution API defines them. Inputs are file contents or digests from
`putBlob()`, by path. `outputs` lists every output file by path, including the
files inside a declared output directory. Each upload is held in memory while it is
sent, so keep input files small enough for a browser tab.

The executor can also run in the browser. `createExecutor` answers the same
calls from memory and runs commands you write as JavaScript functions.
`serveWorker` serves it from a Web Worker, and `workerFetch` connects a
`Compute` to that worker:

```js
// worker.mjs
import { createExecutor, serveWorker } from "@tuist/struo/browser/compute";

serveWorker(createExecutor({
  commands: {
    upper: ({ argv: [, input, output], files }) => ({
      files: { [output]: new TextDecoder().decode(files.get(input)).toUpperCase() },
    }),
  },
}));
```

```js
// page
import { Compute, workerFetch } from "@tuist/struo/browser/compute";

const worker = new Worker(new URL("./worker.mjs", import.meta.url), { type: "module" });
const compute = new Compute({ url: "https://executor.worker", fetch: workerFetch(worker) });
await compute.run({ argv: ["upper", "a.txt", "b.txt"], inputs: { "a.txt": "hi" }, outputs: ["b.txt"] });
```

An application can then test against an executor in the page and point the
same code at a remote fleet by changing the `url`. The
[browser compute example](https://github.com/tuist/struo/tree/main/packages/js/examples/browser-compute)
shows a full page, with cancellation and cache hits.

## Build a graph in the browser

This needs an SDK released after Struo 4.13.1.

The first build loads the Starlark evaluator and scheduler as a separate Wasm module. The tab plans
the build and sends commands to a `Compute` executor. Use a trusted manifest and a gateway that
authorizes the current user. Keep provider credentials on the server.

```javascript
import { Graph } from "@tuist/struo/browser";
import { Compute } from "@tuist/struo/browser/compute";

const remote = new Compute({ url: new URL("/compute", location.origin).href });
const graph = Graph.fromStarlark('load("rules.star", "declare")\ndeclare()', {
  "rules.star": `def declare():
    genrule(name="words", srcs=["words.txt"], outs=["sorted.txt"], cmd="sort $< > $@")`,
  "words.txt": "pear\nfig\n",
});
const { targets } = await graph.build({ remote, targets: ["words"], timeoutMs: 30000, onEvent: console.log });
const output = targets.words.outputs[".struo/out/words/sorted.txt"];
console.log(new TextDecoder().decode(await remote.getBlob(output)));
```

Use `Graph.fromWorkspace("app/struo.star", files)` to select a directory inside the supplied
map. Its modules and inputs must also have the `app/` prefix. No disk access is needed.
Use `Graph.fromFiles(files)` with a `struo.star` entry or omit that entry to use `.target()`
as in Node. Supply text, `Uint8Array`, `ArrayBuffer`,
`{ base64: encoded }`, an executor digest from `remote.putBlob`, or `{ directory: true }`.
A file may also be a function of an `AbortSignal` returning contents or a promise. Struo reads
Starlark modules during loading and requests source bytes when needed. Keep each snapshot stable
until the build finishes. Pass `signal` to `build` to cancel, including during a lazy read.
`timeoutMs` limits each remote command. `memoryLimit` controls concurrent work and input reads,
not the browser's total memory use.

Use root-level `genrule`, `filegroup` and `alias` targets. Browser builds support `load`, `glob`
and `select` with `config` keys `token`, `os` and `arch`. They don't discover native projects,
start processes, or read a local checkout. Use the native SDK for other rules or executable inputs.
The browser accepts up to 256 targets, 256 input paths, 32 modules and 128 KiB of declarations.

## Browser execution

The separate `@tuist/struo/browser/execution` entry point supports two dispatch
paths: named operations in same-origin tabs and GitLab CI pipelines. Neither
path runs arbitrary native commands inside the browser.

### Across tabs

In a worker tab, install the operations your application permits:

```js
import { init, Cache } from "@tuist/struo/browser";
import { serveTab } from "@tuist/struo/browser/execution";

await init();
const cache = new Cache({ databaseName: "blog-demo" });
const worker = serveTab({
  memoryLimitBytes: 64 * 1024 * 1024,
  handlers: {
    uppercase: async ({ inputs }, { signal }) => {
      signal.throwIfAborted();
      const source = new TextDecoder().decode(await cache.getBlob(inputs.source));
      const output = await cache.putBlob(source.toUpperCase());
      return { exitCode: 0, outputs: { "output.txt": output } };
    },
  },
});
// Call worker.close() when this tab should stop accepting work.
```

From another tab at the same origin:

```js
import { init, Cache } from "@tuist/struo/browser";
import { TabExecutor } from "@tuist/struo/browser/execution";

await init();
const cache = new Cache({ databaseName: "blog-demo" });
const source = await cache.putBlob("hello from another tab");
const executor = new TabExecutor();
try {
  const { result, workerId } = await executor.execute({
    operation: "uppercase", inputs: { source }, args: [],
    memoryBytes: 1024 * 1024,
  }, { timeoutMs: 10_000 });
  console.log(workerId, new TextDecoder().decode(await cache.getBlob(result.outputs["output.txt"])));
} finally {
  executor.close();
  await cache.close();
}
```

Replace the example handler with a browser-compatible compiler to distribute
compilation. Both sides must use the same database and `channelName` (default:
`struo-execution`). A task's description is limited to 64 KiB, so store larger data
as blobs and pass their digests.

Workers reserve each task's declared `memoryBytes` against their own
`memoryLimitBytes` before offering to execute it, and one worker receives the
task. The browser doesn't enforce these numbers. Supply realistic estimates and use
Web Workers for CPU-heavy handlers to avoid blocking a tab's UI.

`execute()` accepts an `AbortSignal`. Cancellation asks the handler to stop;
the worker keeps its reservation until the handler settles. A timeout or
closed executor means completion is unknown. The SDK does not retry claimed
work or promise exactly-once effects after a tab crashes. Unsupported
operations and unavailable workers time out. Keep worker tabs open and expect
browsers to throttle background tabs. Cache lookup and action-result storage
remain explicit caller decisions.

All same-origin pages can access the channel and database. Use this only among
trusted pages; a channel name does not authenticate a worker or isolate
tenants. Handlers must validate their own inputs and return an action result
with blob digests.

### OAuth2 login

Register a public (non-confidential) OAuth application with your provider and
an exact same-origin callback URL. Do not put a client secret in a web page.
The authorization and token endpoints must support authorization-code PKCE
with S256; token and revocation endpoints must permit your origin through CORS.
Use HTTPS. HTTP loopback URLs work for local development.

For GitLab, register an application with the `api` scope and configure:

```js
import { OAuth2Client } from "@tuist/struo/browser/execution";

const auth = new OAuth2Client({
  authorizationEndpoint: "https://gitlab.com/oauth/authorize",
  tokenEndpoint: "https://gitlab.com/oauth/token",
  revocationEndpoint: "https://gitlab.com/oauth/revoke",
  clientId: "YOUR_PUBLIC_CLIENT_ID",
  redirectUri: `${location.origin}/oauth/callback`,
  scopes: ["api"],
});

// In a login click handler:
// location.assign(await auth.authorizationURL());

// On the callback page, recreate auth with the same configuration:
if (location.pathname === "/oauth/callback" && location.search) {
  await auth.completeAuthorization();
}
```

The client keeps a single-use verifier and state in sessionStorage for up to
ten minutes, checks the callback, and strips the authorization response from
the page URL. Tokens stay in memory, so a full page reload or navigation to
another document requires another login. `auth.logout()` clears local
authentication immediately; await it to revoke current and replacement tokens
through the revocation endpoint. It rejects if revocation fails, but local
logout still applies.

Treat XSS protection as part of your authentication boundary. The SDK cannot
protect tokens from compromised scripts on your origin. Use only trusted
provider URLs and avoid logging tokens, callback URLs, or pipeline variables.

### GitLab pipelines

Configure a project with a CI job that performs the compilation and publishes
its output as an artifact. The logged-in user needs permission to run pipelines
on the selected ref. Dispatching creates a real pipeline and may consume paid
runner time, so call it only after the user requests execution.

```js
import { GitLabExecutor } from "@tuist/struo/browser/execution";

const remote = new GitLabExecutor({ project: "your-group/your-project", auth });
const pipeline = await remote.execute({
  ref: "main",
  variables: { BUILD_MODE: "demo" },
}, { timeoutMs: 300_000, signal: controller.signal });

if (pipeline.status !== "success") throw new Error(`Pipeline ${pipeline.status}`);
const jobs = await remote.jobs(pipeline.id);
const job = jobs.find((job) => job.name === "compile" && job.status === "success");
if (!job) throw new Error("No successful compile job");
const artifact = await remote.storeArtifact({
  jobId: job.id, path: "dist/output.js", cache,
  maxBytes: 4 * 1024 * 1024,
});
console.log(new TextDecoder().decode(await cache.getBlob(artifact)));
```

Create `controller` with `new AbortController()` and reuse an initialized cache
and the authenticated `auth` client. Supply `url` to target a self-managed
GitLab instance. Artifact downloads follow redirects, which may require CORS
support on the artifact host too. The byte limit applies before cache storage.
The job listing returns at most 100 jobs.

`dispatch()` returns a pipeline without waiting. Use `get()` and `cancel()`
to manage it yourself, or `execute()` to poll until success, failure,
cancellation, or skipping. On a wait error, timeout, or abort, `execute()`
attempts to cancel the pipeline it created; check GitLab if cancellation
fails. A lost submission response may mean a pipeline exists even though the
SDK reports an error, so check the project's pipelines before retrying.
Cancellation and deadlines also apply while waiting for authentication.

This adapter passes refs and variables to an existing CI configuration. It
does not transfer IndexedDB inputs, provision runners, or implement the native
remote-execution protocol. Pipeline refs can move, so the SDK does not cache
pipeline execution as a Struo action. Include compiler versions and immutable
input identities when building action keys in your application.

## Read next

- [JavaScript SDK](/guide/sdk/javascript): use the cache and build graphs from Node.js.
- [Bazel Remote APIs](/guide/infrastructure/reapi): set up a service that runs the commands.
