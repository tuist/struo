# Browser build experiment

The Browser builds channel at `/browser-build/` runs the entire catalog demo
in the tab. The TV folds the manifest and rule module under **Edit Starlark**.
Open the channel in its own tab for the full editor. Play ships only static
assets. Device sign-in and remote builds require the separate private gateway.

Run these commands here with the repository's Rust toolchain, Node 22 or newer,
the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.130 installed.
On Linux x86_64 the build downloads and verifies the CLI if needed.

```sh
export OUT_DIR="$(mktemp -d)"
mise exec -- bash build.sh
node --test session.test.mjs gateway.test.mjs
PORT=8080 node serve.mjs
```

Open `http://localhost:8080/`. The page schedules actions in Wasm and sends
gRPC-web requests to a separate Node process. The preview accepts only the
four sample operations: scan, sort, merge and unique. Use sample data only.
The executor keeps blobs and action results in memory for up to 15 minutes
per page. Reload to start fresh. Do not deploy the preview server.

Serving just the contents of `OUT_DIR` runs the same actions in a Web Worker
instead. Both modes need a secure context (HTTPS or localhost). Neither uses
Tuist credentials, shared memory or cross-origin isolation.

Each build evaluates the editable root `struo.star` with Rust Starlark and
Struo's manifest recorder in a disposable Wasm worker. `glob()` sees the
snapshot's files and directories. `load()` resolves modules inside the same
snapshot. The worker loads Struo's common and general prelude
and calls the built-in `genrule`, `alias` and `filegroup` implementations. The host
supplies exact sources, provider files and a Linux execution platform.
Try `$(locations ./parts)` in place of `$(SRCS)` in the merge command.
Only the sample operations have matching executors. There is no automatic
project discovery, arbitrary host probing or general shell access in the preview.
The last declaration selects the displayed output. Set `deduplicate` to
`False` to remove the final action and keep both pears. Try invalid syntax:
the page should report a source location without submitting any work.

With the original manifest, build twice. Expect four executions, then four hits. Replace the first list
with `Mango` and rebuild. Only the second sort should hit, and the output
should contain Fig, Lemon, Mango and Pear, one per line.

The tab and CLI compile the same fixed-graph scheduling loop, critical-path
ranking and dependency release logic. The browser driver awaits JavaScript
promises instead of Tokio tasks. Deferred target graphs, early outputs, local
resource accounting and target outcome reuse still require the native engine.
JavaScript builds the action requests, hashes inputs and handles cache lookups.

Open `/?discover` to start with a scan. The browser verifies its result,
then passes up to 128 bytes to a fixed Starlark planner. Wasm and the CLI
share the artifact checks, planner invocation and promised-output checks.
Clear one list to remove a sort and the merge. The browser schedules the
resulting actions as a second batch. It cannot expand arbitrary target kinds.

## Restricted Linux preview

After building the static files, run `bash linenoise/prepare.sh` with the
same `OUT_DIR`, then `PINNED_LINENOISE=1 PORT=8082 node serve.mjs`.
The script prints the path of a temporary CLI project. It adds our manifest
to upstream Linenoise 1.0. Remove that directory after comparing results.

The server runs only fixed recipes with server-owned files in fresh
directories. It verifies input bytes against the pinned sources and its own
earlier outputs, ignores client environment variables and never passes a
browser command to a shell. This preview is not a general code sandbox.
The `/?library` page uses Struo's unchanged generated-header example and
the built-in `c_library` implementation with the worker's compiler metadata.
The adapter covers a private generated header, compilation and archiving,
not arbitrary attributes, public headers or cross-compilation.

## Private Tuist device sign-in

Use a trusted, isolated machine and browser profile. Keep this server on
loopback, without a portal or proxy. Prepare the static files and Linenoise
fixture as above. With a disposable project that has remote execution enabled,
run `TUIST_BUILD_PROJECT=account/project PORT=8083 node serve.mjs` and open
`http://127.0.0.1:8083/` on that machine. Never set `LOCAL_NATIVELINK` for this mode.

Choose **Sign in with Tuist**, open Tuist, enter the displayed code and approve
only your own request. Return to the tab, check the project and commands, then
choose **Build program**. This can consume remote compute and write cache entries.
Use **Sign out** when finished. A running remote action may still finish.

The device credential has your user permissions. The gateway keeps the access
token in memory for at most ten minutes and discards the refresh token. It
checks the configured project's capabilities and adds the account and project
to each allowed build RPC. The browser gets an opaque HttpOnly session cookie.
Use a dedicated test project: the gateway allows editable commands, does not
isolate builds from that project's cache and supports only small batch transfers.

## Local NativeLink test

Use a disposable, trusted Linux environment with GCC, binutils and Python 3.
The worker can execute arbitrary commands. Never expose these ports or the
bridge through a portal. Start NativeLink 1.9.5 with its `basic_cas.json5`
example, changing both listener addresses to `127.0.0.1` and using fresh
storage. The bridge expects the public gRPC service on port 50051.

Use a separate `OUT_DIR` for this test. With GitHub CLI available, fetch
the pinned Linenoise 1.0 sources, license and matching CLI workspace:

```sh
export OUT_DIR="$(mktemp -d)"
mise exec -- bash build.sh
project=$(bash linenoise/prepare.sh)
(cd "$project" && struo build release && sha256sum .struo/out/release/linenoise_example)
LOCAL_NATIVELINK=1 PORT=8081 node serve.mjs
```

Open `http://127.0.0.1:8081/` on that machine. Choose Local test sign-in.
The same-origin gateway uses an ephemeral OAuth test issuer with one fixed
identity. It checks PKCE, session, project, origin and CSRF and forwards
only the demo RPCs to loopback. It does not authenticate a real user or
isolate commands. Never use real credentials. The session expires after
15 minutes. Reload to sign in again. Remove the temporary project when done.

Compare the downloaded executable with the CLI output on the same machine.
Build again and change `hello>` in `src/example.c`. Expect four hits on
the second build and only `linenoise.o` reused after the edit.
Invalid C should skip linking and stripping.
Open `/?slow` to delay the first compilation by twelve seconds without caching
it. Cancel while the worker is running. The tab closes the Execute stream and
skips dependent actions, but NativeLink may finish the command. Stop both
servers after the test.
