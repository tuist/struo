# Rust SDK

The `struo` crate gives an async Rust program Struo's cache, graphs and execution providers. The SDKs for the other languages are built on it, and it offers a little more than they do: you can [read a blob as a seekable file](#stage-blobs-for-read-only-access) and [write one as you produce it](#write-blobs-from-a-producer), without holding it in memory.

## Installation

The SDK requires Rust 1.100.1 or later. Add the crate and an async runtime to
your `Cargo.toml`:

```toml
[dependencies]
struo = { git = "https://github.com/tuist/struo" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

Cargo builds the crate from the Struo repository, because it isn't on crates.io. The first download needs about 1.5 GB of disk space. To stay on
one [release](https://github.com/tuist/struo/releases), add its version as the `tag`.

## Quick start

Store a first blob in the default local cache and read it back:

```rust
#[tokio::main]
async fn main() -> struo::Result<()> {
    let cache = struo::Cache::new();
    let digest = cache.put_blob(b"hello").await?;
    let bytes = cache.get_blob(digest).await?;

    assert_eq!(bytes, b"hello");
    Ok(())
}
```

### Open a cache

`struo::Cache` is the cache client. It is cheap to clone and can be reused
for every operation. Choose a constructor by which cache you want to use:

| API | Use |
| --- | --- |
| `Cache::new()` | Opens the [default local cache](/reference/sdk#choose-a-cache). |
| `Cache::local(root)` | Opens an isolated local cache at a caller-owned root. |
| `Cache::from_workspace(root)` | Resolves the same effective provider as the command line for this workspace, including object storage and HTTP cache providers. Returns a `Result`. When the machine has no credential for the provider, it returns a cache that uses only the local tier, as the command line does; `cache.provider().missing_credential()` returns the reason. |
| `CacheOptions::new()` | Combines `root(path)` or `workspace(path)` with [infrastructure your program describes](#set-infrastructure-at-run-time). `open()` returns the cache. |
| `Cache::with_provider(cache)` | Wraps an existing `CacheProvider`. |

To display diagnostics or pass the provider into code that already works with
content-addressed storage, use `provider()` for the underlying `CacheProvider`
and `root()` for its local root directory.

### Set infrastructure at run time

Pass an `Infrastructure` to choose the shared cache and the execution provider in your program, and to
supply their credentials. This example also needs the `serde_json` crate. The last line builds a
[graph](#build-a-graph) there:

```rust
use serde_json::json;
use struo::{CacheOptions, Infrastructure, Remote};

let infrastructure = Infrastructure::new()
    .provider(
        "farm",
        json!({
            "kind": "reapi",
            "url": "grpcs://build.example.com",
            "platform": {"OSFamily": "linux"},
            "auth": {"kind": "bearer", "token_env": "FARM_TOKEN"},
        }),
    )
    .cache("farm")
    .execution("farm")
    .credential("FARM_TOKEN", token);
let cache = CacheOptions::new().infrastructure(infrastructure).open()?;

let report = graph.build().cache(cache).remote(Remote::Workspace).run(|_| {}).await?;
```

It overrides what a workspace declares, for this cache and for the builds and commands that use it. See
[infrastructure at run time](/reference/sdk#infrastructure-at-run-time) for the fields.

## Blobs

A blob is any data you store, such as a file or a log. Storing it returns a digest,
a fingerprint of the content, which you use to read it back.

| API | Use |
| --- | --- |
| `struo::Digest::of_bytes(bytes)` | Returns the content digest for bytes without storing them. |
| `put_blob(bytes)` | Stores bytes and returns their content digest. |
| `put_stream(reader)` | Stores an asynchronous reader with bounded memory use. |
| `put_file(path)` | Stores a file without loading it completely into memory. |
| `get_blob(digest)` | Reads bytes for a digest. |
| `get_blob_to_file(digest, path)` | Writes a blob to a file, creating parent directories, and returns its byte count. |
| `has_blob(digest)` | Returns whether a blob exists. |
| `put_tree(path)` | Stores a file or directory and returns the digest a command's input takes. |
| `get_tree(digest, path)` | Restores a stored file or directory, such as a command's output. |

Prefer the file and stream methods for logs, archives, compiler outputs, and
other payloads whose size is not tightly bounded.

If you know the exact byte count, use
`cache.provider().put_stream_sized(reader, Some(length)).await`. It needs less
memory and rejects shorter or longer input before storing it. Include any headers you write in
the byte count. Pass `None` for an open-ended stream; the existing `put_stream`
method keeps that behavior. A length mismatch does not replace an existing blob.

## Action keys and results

An action key identifies one piece of work by everything that affects its result.
`ActionKeyBuilder` builds one. Start with a namespace that belongs to your tool,
then add labeled values and digests, in the same order every time:

```rust
let source = cache.put_file("inputs/source").await?;
let mut key = struo::ActionKeyBuilder::new("example.compile");
key.push_bytes("tool", "compiler")
    .push_bytes("configuration", "release")
    .push_digest("source", source);
let action = key.finish();
```

Changing the namespace, a label, an input value, a digest, or input order
produces a different action key.

An action result associates an action digest with an exit code, stdout digest,
stderr digest, and output digests:

```rust
use std::collections::BTreeMap;

#[tokio::main]
async fn main() -> struo::Result<()> {
    let cache = struo::Cache::new();
    let stdout = cache.put_blob(b"compiled").await?;
    let mut key = struo::ActionKeyBuilder::new("example.compile");
    key.push_bytes("tool", "example");
    let action = key.finish();
    let result = struo::ActionResult {
        exit_code: 0,
        stdout: Some(stdout),
        stderr: None,
        outputs: BTreeMap::new(),
    };

    cache.put_action_result(action, &result).await?;
    let cached = cache.get_action_result(action).await?;

    assert_eq!(cached, Some(result));
    Ok(())
}
```

These methods store and retrieve metadata for a completed action. They do not
run commands. The caller executes the work, includes every relevant input in
the action key, and decides which blob digests belong in the result.

| API | Use |
| --- | --- |
| `put_action_result(action, result)` | Stores a cached result for an action digest. |
| `get_action_result(action)` | Returns a cached result when one exists. |
| `forget_action(action)` | Removes one cached action result and returns whether one existed. Referenced blobs are left intact. |
| `stats()` | Returns local cache statistics. |
| `collect_garbage(max_bytes)` | Removes the least recently used local entries until the cache fits in `max_bytes`. Entries used within the last hour stay. |

## Build a graph

Describe a [graph](/reference/sdk#graphs-in-a-program) with the kinds and arguments you would write in
`struo.star`, and build it on this machine:

```rust
use struo::{Graph, Target};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let report = Graph::new("/srv/jobs/42")
        .target(
            Target::new("genrule", "words")
                .set("srcs", vec!["words.txt"])
                .set("outs", vec!["sorted.txt"])
                .set("cmd", "sort $< > $@"),
        )
        .target(
            Target::new("genrule", "count")
                .set("srcs", vec!["./words"])
                .set("outs", vec!["count.txt"])
                .set("cmd", "wc -l < $< > $@"),
        )
        .build()
        .targets(["count"])
        .run(|_event| {})
        .await?;

    for path in report.targets[0].outputs.keys() {
        print!("{}", std::fs::read_to_string(format!("/srv/jobs/42/{path}"))?);
    }
    Ok(())
}
```

`Graph::from_workspace(root)` uses the graph the command line loads in a directory instead. `build()`
returns a `Build` with these options:

| Option | Use |
| --- | --- |
| `targets(names)` | Names what to build, with its dependencies. By default, every target you added. A workspace needs at least one name. |
| `remote(provider)` | `Remote::Workspace` uses the [execution provider](/reference/sdk#where-commands-run) the cache's infrastructure or the workspace chooses, a string uses the infrastructure of that name, and a `RemoteExecution` describes a provider. By default, commands run on this machine. |
| `cache(cache)` | Uses this `Cache` instead of the one the directory configures. |
| `config(name, value)` | Sets a build setting, such as `config("os", "linux")`, as `--config` does. |
| `memory_limit(bytes)` | Reserves this much [memory](/reference/sdk#memory-for-builds) for the build. |

`run` returns a `BuildReport` with the requested targets in order. Each has its `target` name, its
`kind`, whether it was `cached`, its `action_digest`, and its `outputs`: paths relative to the graph's
directory, with the digest `cache.get_tree` restores each from, or `None` when that isn't known.

### Build from a file snapshot

This needs version 4.14.0 or later of the SDK.

`Graph::from_workspace(path)` accepts a directory or its `struo.star` file. For inline source,
use `Graph::from_starlark(source, files)?`. Supply modules and inputs as `GraphFile` values
keyed by relative path, or pass `BTreeMap::new()` for a self-contained manifest.

Use `Graph::from_files` with a [trusted snapshot](/reference/sdk#file-snapshots) and a cache.
When `struo.star` is present, select targets with `.targets(["words"])` instead of adding them.

```rust
use struo::{Cache, Graph, GraphFile, Target};

let cache = Cache::new();
let graph = Graph::from_files([(
    "words.txt".into(), GraphFile::Text("pear\nfig\n".into()),
)].into()).target(Target::new("genrule", "words")
    .set("srcs", vec!["words.txt"])
    .set("outs", vec!["sorted.txt"])
    .set("cmd", "sort $< > $@"));
let report = graph.build().cache(cache.clone()).run(|_| {}).await?;
for digest in report.targets[0].outputs.values().flatten() {
    cache.get_tree(*digest, "sorted.txt").await?;
}
```

Use `GraphFile::Bytes { bytes, executable }` for binary data, `GraphFile::Blob { digest }` for
a cached blob, and `GraphFile::Directory { directory: true }` for an empty directory.

### Follow progress

`run` calls your function with each `BuildEvent`:

```rust
use struo::{BuildEvent, Remote};

let report = graph
    .build()
    .remote(Remote::Workspace)
    .run(|event| match event {
        BuildEvent::TargetFinished { target, cached, .. } => println!("{target} (cached: {cached})"),
        BuildEvent::Log { text, .. } => print!("{text}"),
        _ => {}
    })
    .await?;
```

| Event | Fields |
| --- | --- |
| `Planned` | `count` more targets are going to be built. |
| `TargetStarted` | `target` |
| `ActionFinished` | `target`, `name`, `succeeded`, `cached`, `exit_code`, `duration` |
| `TargetFinished` | `target`, `succeeded`, `cached`, `duration` |
| `Log` | `stream`, which is `Stdout` or `Stderr`, and `text`. Commands that run at the same time share one log. |
| `Dropped` | `count` events were lost because they came faster than you read them. |

To [stop](/reference/sdk#stop-a-build) a build, drop its future.

## Run a command

`Compute` runs one command on an execution provider and caches its result. The command receives only
the inputs you pass by digest and returns only the outputs you declare.

By default, `make` runs at the action root, so it needs both `Makefile` and `src/`
there. Configure an execution provider with Make and your compiler on the worker.
Run this example from the workspace root. The `app` rule must write `out/app`.

```rust
use std::time::Duration;
use struo::{Cache, Compute, RemoteAction};

#[tokio::main]
async fn main() -> struo::Result<()> {
    let cache = Cache::from_workspace(".")?;
    let compute = Compute::from_cache(&cache, None)?;

    let action = RemoteAction::new(["make", "-j8", "app"])
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .input("Makefile", cache.put_tree("Makefile").await?)
        .input("src", cache.put_tree("src").await?)
        .output("out/app")
        .timeout(Duration::from_secs(10 * 60));

    let run = compute.run(&cache, action).await?;
    println!("exit {} on {} (cached: {})", run.result.exit_code, run.placement, run.cached);
    if let Some(app) = run.result.outputs.get("out/app") {
        cache.get_tree(*app, "app").await?;
    }
    Ok(())
}
```

| API | Use |
| --- | --- |
| `Compute::from_cache(&cache, None)` | Uses the execution provider of the cache's infrastructure or workspace, or the infrastructure you name instead of `None`. |
| `Compute::from_workspace(root, None)` | Uses the execution provider the command line uses for a workspace, or the infrastructure you name instead of `None`. |
| `Compute::new(pool)` | Uses these `RemoteExecution` providers, in order of preference. |
| `Compute::with_state_root(path)` | Keeps cleanup records for remote sandboxes in this directory instead of the user's data directory. |
| `Compute::with_memory_limit(bytes)` | Limits the memory of actions that run on this machine, instead of sharing the [budget for builds](/reference/sdk#memory-for-builds). |

| Option of `RemoteAction` | Use |
| --- | --- |
| `env(name, value)`, `cwd(path)` | Sets an environment variable, and the directory to run in. |
| `input(path, digest)` | Places stored content at a path. |
| `output(path)` | Declares a file or directory the command produces. |
| `timeout(duration)` | Stops the command after this long. |
| `cpus(count)`, `memory_bytes(bytes)`, `platform(platform)` | What the command needs. See [how a command is placed](/reference/sdk#how-a-single-command-is-placed). |
| `accept_undeclared_size()` | Also uses providers that don't say how large their machines are. |
| `cache_policy(policy)` | `CachePolicy::ReadWrite` by default, `WriteOnly`, or `Off`. |

To stop a command, drop its future. Its output arrives when it ends. To follow output while a command
runs, build a [graph](#build-a-graph) with it.

## Handle errors

Fallible SDK operations return `struo::Result<T>`. To decide how to handle a failure,
match on the `struo::Error` in `Err(error)` and its [kind](/reference/sdk#error-kinds):

| Error | Meaning |
| --- | --- |
| `Error::Cache(error)` | The cache failed. `error.kind()` is an `ErrorKind`, such as `NotFound` or `Unavailable`. |
| `Error::Build(failure)` | A graph couldn't be built. `failure.kind` is `InvalidGraph`, `TargetFailed`, or `Service` with the `ErrorKind` of a cache or provider that failed. |
| `Error::Unplaceable { rejections }` | No provider can run the command. Each entry names a provider and its reason. |
| `Error::Execution(error)` | Struo couldn't start, run, or capture the command. |
| `Error::Configuration(error)` | The workspace or an option needs fixing. |
| `Error::InvalidDigest(_)`, `Error::InvalidPath { .. }` | The call needs fixing. |

`Error::is_unavailable()` is true whenever a cache or provider didn't answer, whichever of these it is:

```rust
match cache.get_action_result(action).await {
    Ok(Some(result)) => replay(result),
    Ok(None) => run_and_store().await?,
    Err(error) if error.is_unavailable() => run_without_cache().await?,
    Err(error) => return Err(error.into()),
}
```

A `BuildFailure` also has the `target` at fault, when Struo knows it. For a mistake in the graph, its
`code`, `attribute`, and `repairs` say what to change. Keep a wildcard arm when you match on a kind,
because later versions can add some.

Use `digest_from_hex(hex)` to read a digest from text. It accepts 64 lowercase hexadecimal characters.

## Stage blobs for read-only access

Use `cache.provider().stage_blob(&digest, parent).await` to prepare a blob for
read-only, seekable access without loading the whole payload into memory. The
parent directory must already exist and is owned by the caller. The returned
`StagedBlob` owns its temporary storage; `into_reader()` transfers that
ownership to a `StagedBlobReader` implementing synchronous `Read` and `Seek`.
Neither type exposes a mutable file handle or storage path. Dropping the lease
or its reader removes the temporary storage.

Staged blobs are verified before a reader is returned. A successful lease stays
readable even if the cache later removes the original blob. Corrupt local
content is removed; a remote provider refetches it once before staging fails.
Destinations written by `get_blob_to_file` remain independent, mutable copies.

`stage_blob_guarded(&digest, parent, guard)` additionally keeps a
`Send + 'static` guard alive while remote download and local decoding run. If
staging is cancelled, active workers hold the guard until they finish, so it
can be dropped on a worker thread after the calling future is gone. The
completed lease does not keep the guard.

When you already know a set of required digests,
`cache.provider().prefetch_blobs(&digests).await` fetches missing remote
content into the local tier before staging. A local-only provider does nothing.
Prefetch does not pin content, so later reads and staging still verify it and
recover from eviction or corruption. `prefetch_blobs_guarded(&digests, guard)`
keeps a `Send + 'static` guard alive through active downloads if the caller is
cancelled. Prefetch uses the provider's existing
[transfer budgets](/reference/sdk#transfer-budgets).

## Write blobs from a producer

`cache.provider().put_produced(guard, producer)` stores the output of a
synchronous serializer without writing an intermediate file. The producer runs
on a blocking worker and writes sequential bytes through `std::io::Write`. Both
arguments must be `Send + 'static`. Use `()` as the guard when no lifetime
reservation is needed:

```rust
let digest = cache.provider().put_produced((), |writer| {
    writer.write_all(b"generated content")
}).await?;
```

No blob is published unless the producer and the final encoding succeed.
Dropping the future removes scratch files immediately and makes later writes
fail. Producers must bound their own buffers. Remote mirroring follows the same
size limit as `put_stream`.

Use `put_produced_sized(guard, Some(length), producer)` or
`put_produced_pipelined_sized(guard, Some(length), producer)` when you know the
producer's exact byte count. Both methods validate the count before publication
and preserve the existing guard, cancellation, and remote-mirroring behavior.
Pass `None` when you do not know the length. You still own the producer and its
buffers; these methods do not collect its output in memory to determine its size.

If your integration already owns capacity for two workers, use
`put_produced_pipelined(guard, producer)` to overlap digest calculation with
encoding. Its guard must cover both workers. When that extra capacity is not
available, use `put_produced` instead.

## Read next

- [SDK reference](/reference/sdk): look up cache locations, memory limits, and error kinds.
- [Graph](/guide/graph/): learn what targets are and which kinds exist.
- [Remote cache](/guide/infrastructure/): set up a shared cache or an execution provider.
