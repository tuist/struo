# Ruby SDK

With the `struo` gem, a Ruby tool can skip a slow step when its inputs haven't changed, build a graph, or run a command on an execution provider. Methods return when the work is done, and your other threads keep running in the meantime.

## Installation

Install the gem from RubyGems:

```sh
gem install struo
```

The gem requires Ruby 3.1 or later and includes prebuilt native Struo
libraries for supported platforms. Set `STRUO_LIBRARY_PATH` when you need to
load a custom `libstruo` build.

## Quick start

Store a first blob in the default local cache and read it back:

```ruby
require "struo"

cache = Struo::Cache.new
digest = cache.put_blob("hello")
bytes = cache.get_blob(digest)

raise unless bytes == "hello"
```

### Open a cache

| API | Use |
| --- | --- |
| `Struo::Cache.new` | Opens the [default local cache](/reference/sdk#choose-a-cache). |
| `Struo::Cache.new(local_cache_root:)` | Opens an isolated local cache at a caller-owned root. |
| `Struo::Cache.new(workspace_root:)` | Opens the cache the command line uses for this workspace. |
| `Struo::Cache.new(infrastructure:)` | Opens the cache your program [describes](#set-infrastructure-at-run-time), alone or with either option above. |
| `version` | Returns the linked Struo version. |

### Set infrastructure at run time

Pass `infrastructure` to choose the shared cache and the execution provider in your program, and to
supply their credentials. The last line builds a [graph](#build-a-graph) there:

```ruby
cache = Struo::Cache.new(
  infrastructure: {
    providers: {
      farm: {
        kind: "reapi",
        url: "grpcs://build.example.com",
        platform: { "OSFamily" => "linux" },
        auth: { kind: "bearer", token_env: "FARM_TOKEN" },
      },
    },
    cache: "farm",
    execution: "farm",
    credentials: { "FARM_TOKEN" => token },
  },
)

targets = graph.build(cache: cache, remote: true)
```

It overrides what a workspace declares, for this cache and for the builds and commands that use it. See
[infrastructure at run time](/reference/sdk#infrastructure-at-run-time) for the fields.

## Blobs

A blob is any data you store, such as a file or a log. Storing it returns a digest,
a fingerprint of the content, which you use to read it back. When `bytes` is a string,
the gem stores its bytes.

| API | Use |
| --- | --- |
| `digest(bytes)` | Returns the content digest for bytes without writing them to the cache. |
| `put_blob(bytes)` | Stores bytes and returns their content digest. |
| `put_file(path)` | Stores a file without loading its complete contents into Ruby memory. |
| `get_blob(digest)` | Reads bytes for a digest as a binary string. |
| `get_blob_to_file(digest, path)` | Writes a blob to a file and returns its byte count. |
| `has_blob?(digest)` | Returns whether a blob exists. |
| `put_tree(path)` | Stores a file or directory and returns the digest a command's input takes. |
| `get_tree(digest, path)` | Restores a stored file or directory, such as a command's output. |

Prefer `put_file` and `get_blob_to_file` for logs, archives, compiler outputs,
and other payloads whose size is not tightly bounded.

## Action keys and results

An action key identifies one piece of work by everything that affects its result.
`Struo::ActionKey` builds one from labeled inputs. Add the inputs in the same order
every time, because the order is part of the key:

```ruby
source = cache.put_file("inputs/source")
action_digest = Struo::ActionKey.new("example.compile")
                               .add_bytes("tool", "compiler")
                               .add_digest("source", source)
                               .digest
```

Store and read the result of an action you ran yourself:

```ruby
stdout_digest = cache.put_blob("compiled")
result = Struo::ActionResult.new(exit_code: 0, stdout: stdout_digest)
cache.put_action_result(result, action_digest: action_digest)
cached = cache.get_action_result(action_digest)
output = cache.get_blob(cached.stdout) if cached
```

| API | Use |
| --- | --- |
| `put_action_result(result, action_digest:)` | Stores a cached result for an action digest. |
| `get_action_result(action_digest)` | Returns a cached `Struo::ActionResult`, or `nil` when none exists. |
| `forget_action(action_digest)` | Removes one cached action result and returns whether one existed. Referenced blobs are left intact. |
| `stats` | Returns local cache statistics. |
| `collect_garbage(max_bytes:)` | Removes the least recently used local entries until the cache fits in `max_bytes`. Entries used within the last hour stay. |

## Build a graph

Describe a [graph](/reference/sdk#graphs-in-a-program) with the kinds and arguments you would write in
`struo.star`, and build it on this machine:

```ruby
graph = Struo::Graph.new("/srv/jobs/42")
                    .target(:genrule, "words", srcs: ["words.txt"], outs: ["sorted.txt"], cmd: "sort $< > $@")
                    .target(:genrule, "count", srcs: ["./words"], outs: ["count.txt"], cmd: "wc -l < $< > $@")

targets = graph.build
targets.fetch("count").outputs.each_key { |path| puts File.read(File.join("/srv/jobs/42", path)) }
```

`Struo::Graph.from_workspace(root)` uses the graph the command line loads in a directory instead.
`build` takes these options:

| Option | Use |
| --- | --- |
| `targets:` | Names what to build, with its dependencies. By default, every target you added. A workspace needs at least one name. |
| `remote:` | `true` uses the [execution provider](/reference/sdk#where-commands-run) the cache's infrastructure or the workspace chooses, a string uses the infrastructure of that name, and a hash describes a provider. By default, commands run on this machine. |
| `cache:` | Uses this `Struo::Cache` instead of the one the directory configures. |
| `config:` | Sets build settings, such as `{ os: "linux" }`, as `--config` does. |
| `memory_limit:` | Reserves this many bytes of [memory](/reference/sdk#memory-for-builds) for the build. |

`build` returns a hash of the requested targets by name. Each has its `kind`, whether it was `cached?`,
its `action_digest`, and its `outputs`: paths relative to the graph's directory, with the digest
`get_tree` restores each from, or `nil` when that isn't known.

### Build from a file snapshot

This needs an SDK released after Struo 4.13.1.

`Struo::Graph.from_workspace(path)` accepts a directory or its `struo.star` file. For inline source,
use `Struo::Graph.from_starlark(source, files)`. Supply modules and inputs in a hash keyed by
relative path. Omit `files` for a self-contained manifest.

`Struo::Graph.from_files` takes workspace-relative paths instead of a directory. With a `struo.star`
entry, it loads that workspace and you name the targets to build. Without one, add targets yourself:

```ruby
cache = Struo::Cache.new
graph = Struo::Graph.from_files("words.txt" => "pear\nfig\n")
graph.target(:genrule, "words", srcs: ["words.txt"], outs: ["sorted.txt"], cmd: "sort $< > $@")
targets = graph.build(cache: cache)
cache.get_tree(targets.fetch("words").outputs.values.first, "sorted.txt")
```

Each entry can be UTF-8 text, a binary string (`.b`), `{ digest: hex }` for a BLAKE3 blob in the
cache, `{ directory: true }` for an empty directory, or `{ base64: encoded }` with optional
`executable: true`.

Pass a cache explicitly. Struo removes its private working directory after the build, so use output
digests to restore files. Only build trusted snapshots: their commands can run on your machine.

### Follow progress

Pass a block to receive events as hashes:

```ruby
graph.build(remote: true) do |event|
  case event
  in { event: :target_finished, target:, cached: } then puts "#{target} (cached: #{cached})"
  in { event: :log, text: } then print text
  else nil
  end
end
```

| `:event` | Other keys |
| --- | --- |
| `:planned` | `:count` more targets are going to be built. |
| `:target_started` | `:target` |
| `:action_finished` | `:target`, `:name`, `:succeeded`, `:cached`, `:exit_code`, `:duration_ms` |
| `:target_finished` | `:target`, `:succeeded`, `:cached`, `:duration_ms` |
| `:log` | `:stream`, which is `:stdout` or `:stderr`, and `:text`. Commands that run at the same time share one log. |
| `:dropped` | `:count` events were lost because they came faster than you read them. |

The build [stops](/reference/sdk#stop-a-build) when the block raises, or when the calling thread is
interrupted, for example by `Timeout` or `Thread#kill`.

## Run a command

`Struo::Compute` runs one command on an execution provider and caches its result. The command receives
only the inputs you pass by digest and returns only the outputs you declare.

By default, `make` runs at the action root, so it needs both `Makefile` and `src/`
there. Configure an execution provider with Make and your compiler on the worker.
Run this example from the workspace root. The `app` rule must write `out/app`.

```ruby
cache = Struo::Cache.new(workspace_root: ".")

run = Struo::Compute.new.run(
  cache,
  ["make", "-j8", "app"],
  env: { "PATH" => "/usr/local/bin:/usr/bin:/bin" },
  inputs: {
    "Makefile" => cache.put_tree("Makefile"),
    "src" => cache.put_tree("src"),
  },
  outputs: ["out/app"],
  timeout: 600,
)
cache.get_tree(run.result.outputs.fetch("out/app"), "app") if run.success?
```

Without options, `Compute` uses the execution provider of the cache's infrastructure or workspace.
`Struo::Compute.new(provider: "farm")` uses another infrastructure from either, and
`Struo::Compute.new(pool: [...])` takes providers in order of preference. `state_root:` keeps cleanup
records for remote sandboxes in a directory of your choice.

| Option of `run` | Use |
| --- | --- |
| `env:`, `cwd:` | Environment variables, and the directory to run in. |
| `inputs:` | A hash of paths to digests from `put_tree`. |
| `outputs:` | Files and directories the command produces. |
| `timeout:` | Seconds after which the command is stopped. |
| `cpus:`, `memory_bytes:`, `platform:` | What the command needs. See [how a command is placed](/reference/sdk#how-a-single-command-is-placed). |
| `accept_undeclared_size:` | Also uses providers that don't say how large their machines are. |
| `cache_policy:` | `:read_write` by default, `:write_only`, or `:off`. |

To stop a command, interrupt the thread that runs it, for example with `Timeout` or `Thread#kill`.

## Handle errors

Failures raise `Struo::Error`. React to its [`kind`](/reference/sdk#error-kinds):

```ruby
begin
  cache.get_blob(digest)
rescue Struo::Error => error
  raise unless error.kind == :unavailable

  build_without_cache
end
```

A graph that can't be built raises `Struo::BuildError`, a kind of `Struo::Error`. It also has the
`target` at fault, when Struo knows it. For a mistake in the graph, its `code`, `attribute`, and
`repairs` say what to change.

A missing action result is `nil`, not an error. A wrong argument, such as an unknown option, raises
`ArgumentError`.

## Read next

- [SDK reference](/reference/sdk): look up cache locations, memory limits, and error kinds.
- [Graph](/guide/graph/): learn what targets are and which kinds exist.
- [Remote cache](/guide/infrastructure/): set up a shared cache or an execution provider.
