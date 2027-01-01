# Browser build experiment

Run these commands here with the repository's Rust toolchain, Node 22 or newer,
the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.130 installed.

```sh
export OUT_DIR="$(mktemp -d)"
mise exec -- bash build.sh
node --test session.test.mjs
PORT=8080 node serve.mjs
```

Open `http://localhost:8080/`. The page schedules actions in Wasm and sends
gRPC-web requests to a separate Node process. The preview accepts only the
three sample commands. Use sample data on a trusted loopback connection.
The executor keeps blobs and action results in memory for up to 15 minutes
per page. Reload to start fresh. Do not deploy the preview server.

Serving just the contents of `OUT_DIR` runs the same actions in a Web Worker
instead. Both modes need a secure context (HTTPS or localhost). Neither uses
Tuist credentials, shared memory or cross-origin isolation.

Each build evaluates the editable root `struo.star` with Rust Starlark and
Struo's manifest recorder in a disposable Wasm worker. `glob()` sees the
two supplied filenames. The worker loads Struo's common and general prelude
and calls the built-in `genrule` and `filegroup` implementations. The host
supplies exact sources, provider files and a Linux execution platform.
Try `$(locations ./parts)` in place of `$(SRCS)` in the merge command.
Only the sample operations have matching executors. There is no `load()`,
project discovery, arbitrary host probing or general shell access in the preview.
The last declaration selects the displayed output. Set `deduplicate` to
`False` to remove the final action and keep both pears. Try invalid syntax:
the page should report a source location without submitting any work.

With the original manifest, build twice. Expect four executions, then four hits. Replace the first list
with `Mango` and rebuild. Only the second sort should hit, and the output
should contain Fig, Lemon, Mango and Pear, one per line.

The tab and CLI compile the same fixed-graph scheduling loop, critical-path
ranking and dependency release logic. The browser driver awaits JavaScript
promises instead of Tokio tasks. Deferred expansion, early outputs, local
resource accounting and target outcome reuse still require the native engine.
JavaScript builds the action requests, hashes inputs and handles cache lookups.

## Local NativeLink test

Use a disposable, trusted Linux environment with GCC, binutils and Python 3.
The worker can execute arbitrary commands. Never expose these ports or the
bridge through a portal. Start NativeLink 1.9.5 with its `basic_cas.json5`
example, changing both listener addresses to `127.0.0.1` and using fresh
storage. The bridge expects the public gRPC service on port 50051.

With the same `OUT_DIR`, run `LOCAL_NATIVELINK=1 PORT=8081 node serve.mjs`.
Open `http://127.0.0.1:8081/` on that machine. Build twice and change the
return value in `value.c`. Expect four hits on the second build and only
`main.o` reused after the edit. Invalid C should skip linking and stripping.
Open `/?slow` to delay the first compilation by twelve seconds without caching
it. Cancel while the worker is running. The tab closes the Execute stream and
skips dependent actions, but NativeLink may finish the command. Stop both
servers after the test.
