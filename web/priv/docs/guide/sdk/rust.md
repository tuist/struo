# Rust SDK

Use the `struo` crate to store blobs and action results in a local or shared
Struo cache from Rust applications and tools, with async, bounded-memory APIs.

The crate also [runs actions remotely](#run-actions-remotely) on a configured
execution provider and caches their results. Script execution and graph
builds belong to the command line. See the [SDK overview](/guide/sdk/) to
compare languages.

## Installation

The SDK requires Rust 1.100.1 or later. Add the crate and an async runtime to
your `Cargo.toml`:

```toml
[dependencies]
struo = { git = "https://github.com/tuist/struo" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

The crate is released from the Struo repository for source integration. It is
not currently published to the crates.io registry.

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
across blob and action-result operations. Choose a constructor based on who
owns provider selection:

| API | Use |
| --- | --- |
| `Cache::new()` | Opens the [default local cache](/guide/sdk/#choose-a-cache). |
| `Cache::local(root)` | Opens an isolated local cache at a caller-owned root. |
| `Cache::from_workspace(root)` | Resolves the same effective provider as the command line for this workspace, including Tuist, object storage, and HTTP cache providers. Returns a `Result`. When the machine has no credential for the provider, it returns a cache that uses only the local tier, as the command line does; `cache.provider().missing_credential()` returns the reason. |
| `Cache::with_provider(cache)` | Wraps an existing `CacheProvider`. |

To display diagnostics or pass the provider into code that already works with
content-addressed storage, use `provider()` for the underlying `CacheProvider`
and `root()` for its local root directory.

## Blobs

Blobs are content-addressed byte payloads. Store bytes once, then refer to
them by digest from action results, manifests, or other integration state.

| API | Use |
| --- | --- |
| `put_blob(bytes)` | Stores bytes and returns their content digest. |
| `put_stream(reader)` | Stores an asynchronous reader with bounded memory use. |
| `put_file(path)` | Stores a file without loading it completely into memory. |
| `get_blob(digest)` | Reads bytes for a digest. |
| `get_blob_to_file(digest, path)` | Writes a blob to a file, creating parent directories, and returns its byte count. |
| `has_blob(digest)` | Returns whether a blob exists. |

Prefer the file and stream methods for logs, archives, compiler outputs, and
other payloads whose size is not tightly bounded.

If you know the exact byte count, use
`cache.provider().put_stream_sized(reader, Some(length)).await`. The provider
uses that length to reduce compression workspace allocations and rejects
shorter or longer input before publication. Include any headers you write in
the byte count. Pass `None` for an open-ended stream; the existing `put_stream`
method keeps that behavior. A length mismatch does not replace an existing blob.

## Action keys and results

`ActionKeyBuilder` gives cached automation a versioned, unambiguous identity.
Start with a namespace owned by the integration, then add labeled values and
content digests in deterministic order:

```rust
let source = cache.put_file("inputs/source").await?;
let mut key = struo::ActionKeyBuilder::new("example.compile");
key.push_bytes("tool", "compiler")
    .push_bytes("configuration", "release")
    .push_digest("source", source);
let action = key.finish();
```

Changing the namespace, a label, an input value, a digest, or input order
produces a different action key. Builder memory stays bounded regardless of
input size.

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
[transfer budgets](/guide/sdk/#transfer-budgets).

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

## Run actions remotely

`Compute` runs one command on an execution provider, such as a
[Bazel Remote APIs](/guide/infrastructure/reapi) service or
[Tuist](/guide/infrastructure/tuist), and stores the result in the cache. The
command receives only the inputs you pass by digest and returns only the
outputs you declare:

```rust
use std::time::Duration;
use struo::{Cache, Compute, RemoteAction};

#[tokio::main]
async fn main() -> struo::Result<()> {
    let cache = Cache::from_workspace(".")?;
    let compute = Compute::from_workspace(".", None)?;

    let action = RemoteAction::new(["make", "-j8", "kernel"])
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .input("src", cache.put_tree("src").await?)
        .output("out/vmlinux")
        .cpus(8)
        .memory_bytes(16 << 30)
        .timeout(Duration::from_secs(10 * 60));

    let run = compute.run(&cache, action).await?;
    println!("exit {} on {} (cached: {})", run.result.exit_code, run.placement, run.cached);
    if let Some(kernel) = run.result.outputs.get("out/vmlinux") {
        cache.get_tree(*kernel, "vmlinux").await?;
    }
    Ok(())
}
```

`Compute::from_workspace(workspace, provider)` selects the execution provider
the command line would use for that workspace, or the infrastructure named
`provider`. It does not support a `worker_pool` setting, which only the
command line reads. `Compute::new(pool)` takes an ordered list of `RemoteExecution`
bindings instead. Results are cached per provider, so two providers never
share a result.

`run()` returns a cached result without starting a machine when one exists
and every output it names is still stored. Otherwise it sends the action to
the first provider in the pool whose declared CPU, memory, timeout, and
platform limits fit the request. When no provider fits, it returns
`Error::Unplaceable` with each provider's reason. A provider whose
configuration is incomplete, or whose service cannot report its limits, is
skipped with its error as the reason.

Tuist and Docker report the largest machine they run, and providers that run
on this machine are bounded by its memory budget. Other providers, including
Bazel Remote APIs services and hosted sandboxes, do not declare a machine
size, so they may run an action with fewer CPUs or less memory than it asked
for. An action that asks for more than one CPU, or for a set amount of
memory, skips those providers unless it calls
`RemoteAction::accept_undeclared_size()`.

| API | Use |
| --- | --- |
| `cache.put_tree(path)` | Stores a file or directory, with executable modes and safe symbolic links, and returns the digest an input takes. |
| `cache.get_tree(digest, path)` | Restores a stored file or directory, such as an action output, at a path. |
| `RemoteAction::input(path, digest)` | Places stored content at a path relative to the action root. |
| `RemoteAction::output(path)` | Declares a file or directory the command produces. |
| `RemoteAction::platform(platform)` | Runs only on providers that declare this operating system and architecture, such as `Platform::new("linux", "aarch64")`. |
| `RemoteAction::accept_undeclared_size()` | Also places a sized action on providers that do not declare their machine size. |
| `RemoteAction::cache_policy(policy)` | `ReadWrite` by default; `WriteOnly` always runs and stores the result; `Off` always runs and stores no result, for commands that are not reproducible. Output files are still stored so you can restore them. |
| `Compute::with_state_root(path)` | Keeps cleanup records for remote sandboxes under `path` instead of the user data directory. |
| `Compute::with_memory_limit(bytes)` | Admits actions that run on this machine against `bytes` of memory instead of two thirds of the host's memory. |

Platforms use one spelling for every provider: `linux/aarch64`,
`linux/x86_64`, `macos/aarch64`. `arm64`, `amd64`, and `darwin` are accepted as
aliases. A Bazel Remote APIs infrastructure declares its platform through the
`OSFamily` and `Arch` entries of its `platform` table, Tuist workers run
`linux/x86_64`, and Docker reports the platform of its daemon. An action that
names a platform is never placed on a provider that declares none, and its
result is cached separately from the same action without one.

Only successful results are stored. Every `Compute` without its own memory
limit shares one local memory budget, and each `run()` call has its own retry budget for
infrastructure failures. Output is returned when the action finishes; it is
not streamed while the command runs.

## Errors and types

The crate root re-exports the types an embedder needs:

| Type | Use |
| --- | --- |
| `Digest` | Identifies blobs and action cache entries. |
| `ActionResult` | Stores an action exit code, stdout digest, stderr digest, and output digests. |
| `Stats` | Reports local cache size and entry counts. |
| `StagedBlob` | Owns temporary storage for read-only blob access. |
| `StagedBlobReader` | Reads and seeks within a staged blob while keeping its storage lease. |
| `CacheProvider` | Lower-level cache access for integrations that already own a provider. |
| `TuistCacheConfig` | Configures a manually constructed Tuist cache provider. |
| `ActionKeyBuilder` | Builds a versioned action digest from ordered, labeled inputs. |
| `Result<T>` | Result alias for every fallible SDK operation. |
| `Compute`, `RemoteAction`, `Run`, `CachePolicy` | Run an action remotely and read its outcome. |
| `RemoteExecution` | Names an execution provider for `Compute::new`. |
| `Platform` | Names an operating system and architecture an action runs on. |
| `Error` | Reports invalid digests and paths, cache and execution failures, and actions no provider can run. |

Use `digest_from_hex(hex)` when a digest crosses a string boundary, such as
structured data, configuration, or another process. It accepts 64-character
lowercase BLAKE3 hexadecimal strings and returns `Error::InvalidDigest` for
anything else.

`Error::Cache` wraps a cache failure that can classify itself. Call
`is_not_found()` for confirmed absence, `is_unavailable()` for a remote
service that could not answer, and `is_corrupt()` for content that failed its
integrity check. `kind()` returns the full classification, which also
distinguishes refused credentials, malformed remote answers, configuration
problems, transfers larger than their budget, and local filesystem failures.
Only confirmed absence means the content is not cached; see
[misses, failures, and integrity](/guide/sdk/#misses-failures-and-integrity).

React to cache errors through `kind()` or the `is_*` methods rather than by
matching on the wrapped error's variants, which can change between releases.
Keep a wildcard arm when matching on `kind()`, because new kinds can be added
without a breaking release:

```rust
match cache.get_action_result(action).await {
    Ok(Some(result)) => replay(result),
    Ok(None) => run_and_store().await?,
    Err(struo::Error::Cache(error)) if error.is_unavailable() => run_without_cache().await?,
    Err(error) => return Err(error.into()),
}
```

## Next steps

- [SDK overview](/guide/sdk/): understand cache selection, retries, and
  transfer budgets shared by every SDK.
- [Swift SDK](/guide/sdk/swift): use the same cache from Apple platforms
  through the C library.
- [Infrastructure](/guide/infrastructure/): configure the remote cache that
  `Cache::from_workspace` resolves.
