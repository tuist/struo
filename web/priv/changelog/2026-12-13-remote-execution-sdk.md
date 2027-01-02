---
title: Remote execution and caching for any program
date: 2026-12-13
---

Struo's remote execution and cache are now an SDK. Agent harnesses, build
systems, CI tools, and any other program can send a command to a bigger
machine, get its outputs back by content digest, and skip the work entirely
when the same command already ran. You don't need to adopt a build system to
use them.

Describe the command, the files it reads, and the machine it needs. Struo
places it on the first provider in your pool that declares enough CPUs,
memory, and the right platform, such as a Bazel Remote APIs fleet of
`linux/aarch64` workers, and returns the cached result when one exists.

```rust
use std::time::Duration;
use struo::{Cache, Compute, Platform, RemoteAction};

let cache = Cache::from_workspace(".")?;
let compute = Compute::from_workspace(".", None)?;

let tests = RemoteAction::new(["cargo", "test", "--release"])
    .env("PATH", "/usr/local/cargo/bin:/usr/bin:/bin")
    .input("repo", cache.put_tree("repo").await?)
    .cwd("repo")
    .cpus(8)
    .memory_bytes(16 << 30)
    .platform(Platform::new("linux", "aarch64"))
    .timeout(Duration::from_secs(10 * 60));

let run = compute.run(&cache, tests).await?;
println!("exit {} on {} (cached: {})", run.result.exit_code, run.placement, run.cached);
```

The same call works from Node.js through the `@tuist/struo` npm package, and
waiting on it never blocks the event loop:

```js
const { Cache, Compute } = require("@tuist/struo");

const cache = new Cache({ workspaceRoot: "." });
const run = await new Compute().run(cache, {
  argv: ["npm", "test"],
  env: { PATH: "/usr/local/bin:/usr/bin:/bin" },
  inputs: { app: await cache.putTree("app") },
  cwd: "app",
  cpus: 8,
  memoryBytes: 16 * 1024 ** 3,
  timeoutMs: 10 * 60 * 1000,
});
console.log(run.result.exitCode, run.placement, run.cached);
```

Browsers get their own entry point, `@tuist/struo/browser/compute`, which
talks to any Bazel Remote APIs service over gRPC-web, with no server of your
own in between. The executor can even run in the page: the
[browser compute example](https://github.com/tuist/struo/tree/main/packages/js/examples/browser-compute)
runs commands in a Web Worker and answers repeats from its cache in a few
milliseconds. The C library exposes the same calls for other languages.

See [run a command](/docs/guide/sdk/rust#run-a-command) in the
Rust guide and
[remote execution in the browser](/docs/guide/sdk/javascript/browser#remote-execution-in-the-browser)
in the JavaScript guide.
