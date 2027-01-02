# Elixir SDK

The `struo` package caches results, builds graphs and runs commands on an execution provider from Elixir. It follows the habits of the platform. A call waits in its own process, a build can send its progress as messages, and work stops when the process that started it exits.

The work itself runs outside the schedulers of the Erlang virtual machine, so your other processes stay
responsive.

## Installation

Add the package to `mix.exs`:

```elixir
def deps do
  [
    {:struo, "~> 4.5"}
  ]
end
```

It needs Elixir 1.15 or later. Compiling it downloads a prebuilt library for macOS, for Linux with
glibc 2.35 or later, or for Windows on x86-64, and checks it against the checksum in the package.
You don't need Rust. Set `STRUO_NIF_PATH` while compiling to use a library you built yourself.

## Quick start

Store a first blob in the default local cache and read it back:

```elixir
{:ok, cache} = Struo.Cache.open()
{:ok, digest} = Struo.Cache.put_blob(cache, "hello")
{:ok, "hello"} = Struo.Cache.get_blob(cache, digest)
```

### Open a cache

Open a cache once and share it between processes:

| API | Use |
| --- | --- |
| `Struo.Cache.open()` | Opens the [default local cache](/reference/sdk#choose-a-cache). |
| `Struo.Cache.open(root: path)` | Opens an isolated local cache in a directory. |
| `Struo.Cache.open(workspace: path)` | Opens the cache the command line uses for this workspace. |
| `Struo.Cache.open(infrastructure: map)` | Opens the cache your program [describes](#set-infrastructure-at-run-time), alone or with either option above. |

### Set infrastructure at run time

Pass `infrastructure` to choose the shared cache and the execution provider in your program, and to
supply their credentials. The last line builds a [graph](#build-a-graph) there:

```elixir
{:ok, cache} =
  Struo.Cache.open(
    infrastructure: %{
      providers: %{
        "farm" => %{
          kind: "reapi",
          url: "grpcs://build.example.com",
          platform: %{"OSFamily" => "linux"},
          auth: %{kind: "bearer", token_env: "FARM_TOKEN"}
        }
      },
      cache: "farm",
      execution: "farm",
      credentials: %{"FARM_TOKEN" => token}
    }
  )

{:ok, result} = Struo.Build.run(graph, cache: cache, remote: true)
```

It overrides what a workspace declares, for this cache and for the builds and commands that use it. See
[infrastructure at run time](/reference/sdk#infrastructure-at-run-time) for the fields.

## Blobs

A blob is any data you store, such as a file or a log. Storing it returns a digest,
a fingerprint of the content, which you use to read it back. These functions are in `Struo.Cache`,
except `Struo.digest/1`.

| API | Use |
| --- | --- |
| `Struo.digest(bytes)` | Returns the digest of a binary without storing it. |
| `put_blob(cache, bytes)` | Stores a binary and returns its digest. |
| `put_file(cache, path)` | Stores a file without loading it into memory. |
| `get_blob(cache, digest)` | Reads a blob as a binary. |
| `get_blob_to_file(cache, digest, path)` | Writes a blob to a file and returns its byte count. |
| `has_blob(cache, digest)` | Returns whether a blob exists. |
| `put_tree(cache, path)` | Stores a file or directory and returns the digest a command's input takes. |
| `get_tree(cache, digest, path)` | Restores a stored file or directory, such as a command's output. |

Prefer `put_file` and `get_blob_to_file` for logs, archives, and other data that can be large.

## Action keys and results

An action key identifies one piece of work by everything that affects its result.
`Struo.action_key/2` builds one from labeled inputs. List the inputs in the same order
every time, because the order is part of the key:

```elixir
{:ok, source} = Struo.Cache.put_file(cache, "inputs/source")

{:ok, key} =
  Struo.action_key("example.compile", [
    {:bytes, "tool", "compiler"},
    {:digest, "source", source}
  ])
```

Store and read the result of an action you ran yourself:

```elixir
{:ok, stdout} = Struo.Cache.put_blob(cache, "compiled")
:ok = Struo.Cache.put_action_result(cache, key, %Struo.ActionResult{exit_code: 0, stdout: stdout})
{:ok, cached} = Struo.Cache.get_action_result(cache, key)
```

| API | Use |
| --- | --- |
| `put_action_result(cache, key, result)` | Stores a result under an action key. |
| `get_action_result(cache, key)` | Returns `{:ok, result}`, or `{:ok, nil}` when none exists. |
| `forget_action(cache, key)` | Removes a result and returns whether one existed. The blobs it names stay. |
| `stats(cache)` | Returns local cache statistics. |
| `collect_garbage(cache, max_bytes)` | Removes the least recently used local entries until the cache fits in `max_bytes`. Entries used within the last hour stay. |

The command line keeps its cache small on its own. A service that runs for weeks should collect garbage
from time to time.

## Build a graph

Describe a [graph](/reference/sdk#graphs-in-a-program) with the kinds and arguments you would write in
`struo.star`, and build it on this machine:

```elixir
graph =
  Struo.Graph.new("/srv/jobs/42")
  |> Struo.Graph.target(:genrule, "words",
    srcs: ["words.txt"],
    outs: ["sorted.txt"],
    cmd: "sort $< > $@"
  )
  |> Struo.Graph.target(:genrule, "count",
    srcs: ["./words"],
    outs: ["count.txt"],
    cmd: "wc -l < $< > $@"
  )

{:ok, result} = Struo.Build.run(graph)

for {path, _digest} <- result.targets["count"].outputs do
  IO.puts(File.read!(Path.join(graph.root, path)))
end
```

`Struo.Graph.from_workspace(root)` uses the graph the command line loads in a directory instead. Use
maps for the dictionaries of a target. `run/2` takes these options:

| Option | Use |
| --- | --- |
| `:targets` | Names what to build, with its dependencies. By default, every target you added. A workspace needs at least one name. |
| `:remote` | `true` uses the [execution provider](/reference/sdk#where-commands-run) the cache's infrastructure or the workspace chooses, a string uses the infrastructure of that name, and a map describes a provider. By default, commands run on this machine. |
| `:cache` | Uses a cache from `Struo.Cache.open/1` instead of the one the directory configures. |
| `:config` | Sets build settings, such as `%{os: "linux"}`, as `--config` does. |
| `:memory_limit` | Reserves this many bytes of [memory](/reference/sdk#memory-for-builds) for the build. |
| `:logs` | `false` leaves out what commands print. The default is `true`. |
| `:on_event` | Calls a function with each [event](#follow-progress), in the calling process. |

The result has the requested `targets` by name. Each has its `kind`, whether it was `cached`, its
`action_digest`, and its `outputs`: a map of paths, relative to the graph's directory, to the digest
`Struo.Cache.get_tree/3` restores each from, or `nil` when that isn't known.

### Build from a file snapshot

This needs version 4.14.0 or later of the SDK.

`Struo.Graph.from_workspace(path)` accepts a directory or its `struo.star` file. For inline source,
use `Struo.Graph.from_starlark(source, files)`. Supply modules and inputs in a map keyed by
relative path. Omit `files` for a self-contained manifest.

`Struo.Graph.from_files/1` takes workspace-relative paths instead of a directory. With a `struo.star`
entry, it loads that workspace and you name the targets to build. Without one, add targets yourself:

```elixir
{:ok, cache} = Struo.Cache.open()
graph =
  Struo.Graph.from_files(%{"words.txt" => "pear\nfig\n"})
  |> Struo.Graph.target(:genrule, "words",
    srcs: ["words.txt"], outs: ["sorted.txt"], cmd: "sort $< > $@"
  )

{:ok, result} = Struo.Build.run(graph, cache: cache)
[digest] = Map.values(result.targets["words"].outputs)
:ok = Struo.Cache.get_tree(cache, digest, "sorted.txt")
```

Each entry can be UTF-8 text, a binary, `%{digest: hex}` for a BLAKE3 blob in the cache,
`%{directory: true}` for an empty directory, or `%{base64: encoded}` with optional `executable: true`.

Pass a cache explicitly. Struo removes its private working directory after the build, so use output
digests to restore files. Only build trusted snapshots: their commands can run on your machine.

### Follow progress

`Struo.Build.start/2` takes the same options, except `:on_event`. It returns at once and sends messages
to the calling process, which suits a `GenServer`:

```elixir
defmodule MyApp.Build do
  use GenServer, restart: :temporary

  def start_link(graph), do: GenServer.start_link(__MODULE__, graph)
  def status(pid), do: GenServer.call(pid, :status)
  def cancel(pid), do: GenServer.call(pid, :cancel)

  @impl true
  def init(graph) do
    {:ok, %{build: Struo.Build.start(graph, remote: true), status: :running, finished: []}}
  end

  @impl true
  def handle_call(:status, _from, state) do
    {:reply, Map.take(state, [:status, :finished]), state}
  end

  def handle_call(:cancel, _from, state) do
    :ok = Struo.Build.cancel(state.build)
    {:reply, :ok, %{state | status: :cancelled}}
  end

  @impl true
  def handle_info({:struo, ref, message}, %{build: %{ref: ref}} = state) do
    {:noreply, update(message, state)}
  end

  defp update({:event, {:target_finished, %{target: target}}}, state) do
    %{state | finished: [target | state.finished]}
  end

  defp update({:event, _event}, state), do: state
  defp update({:ok, result}, state), do: %{state | status: {:done, result}}
  defp update({:error, error}, state), do: %{state | status: {:failed, error}}
end
```

The last message is `{:ok, result}` or `{:error, error}`. Before it come events:

| Event | Meaning |
| --- | --- |
| `{:planned, count}` | `count` more targets are going to be built. |
| `{:target_started, target}` | Work on a target began. |
| `{:action_finished, info}` | A command ended. `info` has `target`, `name`, `succeeded`, `cached`, `exit_code`, and `duration_ms`. |
| `{:target_finished, info}` | Work on a target ended. `info` has `target`, `succeeded`, `cached`, and `duration_ms`. |
| `{:log, stream, text}` | Commands printed `text` to `:stdout` or `:stderr`. Commands that run at the same time share one log. |
| `{:dropped, count}` | `count` events were lost because they came faster than they could be sent. |

Messages wait in the process's mailbox until it reads them. Pass `logs: false` when nobody reads what
commands print. The error of a build that fails holds the output of the command that failed either way.

To [stop](/reference/sdk#stop-a-build) a build, call `Struo.Build.cancel/1`, or let the process that
started it exit. Stopping a supervisor therefore stops the builds below it.

## Run a command

`Struo.Compute` runs one command on an execution provider and caches its result. The command receives
only the inputs you pass by digest and returns only the outputs you declare.

By default, `make` runs at the action root, so it needs both `Makefile` and `src/`
there. Configure an execution provider with Make and your compiler on the worker.
This example uses `/srv/app` as the workspace root. The `app` rule must write `out/app`.

```elixir
{:ok, cache} = Struo.Cache.open(workspace: "/srv/app")
{:ok, makefile} = Struo.Cache.put_tree(cache, "/srv/app/Makefile")
{:ok, source} = Struo.Cache.put_tree(cache, "/srv/app/src")
compute = Struo.Compute.new()

{:ok, run} =
  Struo.Compute.run(compute, cache, ["make", "-j8", "app"],
    env: %{"PATH" => "/usr/local/bin:/usr/bin:/bin"},
    inputs: %{"Makefile" => makefile, "src" => source},
    outputs: ["out/app"],
    timeout: :timer.minutes(10)
  )

if run.result.exit_code == 0 do
  :ok = Struo.Cache.get_tree(cache, run.result.outputs["out/app"], "/srv/out/app")
end
```

Without options, `Struo.Compute.new/1` uses the execution provider of the cache's infrastructure or
workspace. `Struo.Compute.new(provider: "farm")` uses another infrastructure from either, and
`Struo.Compute.new(pool: [...])` takes providers in order of preference. `:state_root` keeps cleanup
records for remote sandboxes in a directory of your choice.

| Option of `run/4` | Use |
| --- | --- |
| `:env`, `:cwd` | Environment variables, and the directory to run in. |
| `:inputs` | A map of paths to digests from `put_tree/2`. |
| `:outputs` | Files and directories the command produces. |
| `:timeout` | Milliseconds after which the command is stopped. |
| `:cpus`, `:memory_bytes`, `:platform` | What the command needs. See [how a command is placed](/reference/sdk#how-a-single-command-is-placed). |
| `:accept_undeclared_size` | Also uses providers that don't say how large their machines are. |
| `:cache_policy` | `:read_write` by default, `:write_only`, or `:off`. |

To stop a command, run it in a `Task` and shut the task down.

## Handle errors

Functions return `{:error, %Struo.Error{}}`. React to its [`kind`](/reference/sdk#error-kinds):

```elixir
case Struo.Build.run(graph, remote: true) do
  {:ok, result} -> {:ok, result.targets}
  {:error, %Struo.Error{kind: :unavailable}} -> {:retry, :timer.seconds(30)}
  {:error, error} -> {:error, Exception.message(error)}
end
```

When a graph can't be built, the error also has the `target` at fault, when Struo knows it. For a mistake
in the graph, its `code`, `attribute`, and `repairs` say what to change.

A missing action result is `{:ok, nil}`, not an error. A wrong argument, such as an unknown option,
raises `ArgumentError`.

## Read next

- [SDK reference](/reference/sdk): look up cache locations, memory limits, and error kinds.
- [Graph](/guide/graph/): learn what targets are and which kinds exist.
- [Remote cache](/guide/infrastructure/): set up a shared cache or an execution provider.
