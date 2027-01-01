# C SDK

Reuse a slow step's output in a C tool without starting the `struo` command. To try the cache, store the bytes of `hello`. You'll get a digest, an identifier based on those bytes. Use it to read them back and compare them with the original.

::: cards
- checkup_list [Check a C cache round trip](/reference/sdk#choose-a-cache): Verify the bytes and free each response, including errors.

  Add a small C cache round-trip example to this project. Read https://struo.run/docs-markdown/guide/sdk/c for exact steps and the JSON response and ownership rules.

  Use a new temporary local_cache_root, store hello, parse the returned digest, and retrieve the original bytes. Check each response status and free every owned response, including errors. Compile and run the example with the project's existing build tools; report the commands, byte comparison, and any missing library or header.

  Keep changes local. Do not configure remote services, delete existing cache data, install system software, or commit.
:::

<!-- reference -->

Any language that can call C can use `libstruo` to cache results, build graphs, and run commands on an execution provider. For Rust, Elixir, Swift, Ruby, or JavaScript, choose that language's SDK. Requests and responses use JSON. Free each owned response string, including errors.

## Installation

Build or obtain the shared or static `libstruo` library, then use `struo.h`
from the matching tagged source distribution. Add both to the host build
system: put `struo.h` on the include path and link against `libstruo`.

## Quick start

This complete example stores `hello` in the default local cache and prints the
response:

```c
#include <struo.h>
#include <stdio.h>

int main(void) {
    const char *request = "{\"bytes\":[104,101,108,108,111]}";
    char *response = struo_cache_put_blob_json(request);

    puts(response);
    struo_string_free(response);
    return 0;
}
```

The response contains the blob's digest in `value`. Pass it as `digest` to
`struo_cache_get_blob_json` to read the bytes back.

### Open a cache

Omit cache-selection fields to use the
[default local cache](/reference/sdk#choose-a-cache). Add at most one of these
optional fields to any cache request:

| Field | Use |
| --- | --- |
| `local_cache_root` | Opens an isolated local cache at this path. |
| `workspace_root` | Opens the cache the command line uses for this workspace. |

Beside either field, or alone, [`infrastructure`](#set-infrastructure-at-run-time) describes the shared
cache in your program.

`struo_version` returns the linked Struo version.

### Set infrastructure at run time

Add `infrastructure` to a request to choose the shared cache and the execution provider in your program,
and to supply their credentials:

```json
{
  "infrastructure": {
    "providers": {
      "farm": {
        "kind": "reapi",
        "url": "grpcs://build.example.com",
        "platform": { "OSFamily": "linux" },
        "auth": { "kind": "bearer", "token_env": "FARM_TOKEN" }
      }
    },
    "cache": "farm",
    "execution": "farm",
    "credentials": { "FARM_TOKEN": "<token>" }
  },
  "build": { "root": "/srv/jobs/42", "targets": [], "remote": true }
}
```

It overrides what a workspace declares, for this request only, so pass it with each one. See
[infrastructure at run time](/reference/sdk#infrastructure-at-run-time) for the fields.

## Ownership and responses

Every `struo_*` function that returns `char *` returns an owned UTF-8 string.
Release it with `struo_string_free`, including error responses. All functions
are thread-safe and reentrant.

Requests and responses use [JSON](https://www.json.org/json-en.html).
Responses have one of these shapes:

```json
{ "status": "ok", "value": "..." }
```

```json
{ "status": "error", "kind": "not_found", "message": "..." }
```

## Blobs

A blob is any data you store, such as a file or a log. Storing it returns a digest,
a fingerprint of the content, which you use to read it back.

| Function | Use |
| --- | --- |
| `struo_digest_bytes` | Hashes a byte buffer without touching storage. A null pointer is accepted only with length zero. |
| `struo_cache_put_blob_json` | Stores the `bytes` array from a request. |
| `struo_cache_put_file_json` | Stores the file at `path` without encoding its bytes in the request. |
| `struo_cache_get_blob_json` | Returns the blob for `digest` as a `bytes` array. |
| `struo_cache_get_blob_to_file_json` | Writes the blob for `digest` to `path` and returns its byte count. |
| `struo_cache_has_blob_json` | Returns whether `digest` exists. |
| `struo_cache_put_tree_json` | Stores the file or directory at `path` and returns the digest a command's input takes. |
| `struo_cache_get_tree_json` | Restores the file or directory for `digest` at `path`, such as a command's output. |

Use the file functions for payloads whose size is not tightly bounded.

## Action keys and results

An action key identifies one piece of work by everything that affects its result.
`struo_action_key_json` builds one from a namespace and labeled inputs. List the
inputs in the same order every time, because the order is part of the key:

```json
{
  "namespace": "example.compile",
  "inputs": [
    { "kind": "bytes", "label": "tool", "bytes": [99, 111, 109, 112, 105, 108, 101, 114] },
    { "kind": "digest", "label": "source", "digest": "<64 lowercase hexadecimal characters>" }
  ]
}
```

Pass the returned digest as `action_digest` to the action-result functions:

| Function | Use |
| --- | --- |
| `struo_cache_put_action_result_json` | Stores the `result` object under `action_digest`. |
| `struo_cache_get_action_result_json` | Returns action metadata, or `null` when none exists. |
| `struo_cache_forget_action_json` | Removes action metadata without deleting referenced blobs and returns whether it existed. |
| `struo_cache_stats_json` | Reports statistics for the local cache tier. |
| `struo_cache_collect_garbage_json` | Removes the least recently used local entries until the cache fits in `max_bytes`. Entries used within the last hour stay. |

## Build a graph

Describe a [graph](/reference/sdk#graphs-in-a-program) with the kinds and arguments you would write in
`struo.star`, and build it with
`struo_build_submit_json`:

```json
{
  "build": {
    "root": "/srv/jobs/42",
    "targets": [
      { "kind": "genrule", "name": "words", "srcs": ["words.txt"], "outs": ["sorted.txt"], "cmd": "sort $< > $@" },
      { "kind": "genrule", "name": "count", "srcs": ["./words"], "outs": ["count.txt"], "cmd": "wc -l < $< > $@" }
    ]
  }
}
```

The function returns an `operation` number at once. [Wait for it](#wait-for-an-operation) to get
progress and the outcome. `build` takes these fields:

| Field | Use |
| --- | --- |
| `root` | The directory targets read their files below. |
| `targets` | The targets of the graph. Leave it out to use the graph the command line loads in `root`. |
| `select` | Names what to build, with its dependencies. By default, everything in `targets`. A workspace needs at least one name. |
| `remote` | `true` uses the [execution provider](/reference/sdk#where-commands-run) `infrastructure` or the workspace chooses, a string uses the infrastructure of that name, and an object describes a provider. By default, commands run on this machine. |
| `config` | Sets build settings, such as `{ "os": "linux" }`, as `--config` does. |
| `memory_limit` | Reserves this many bytes of [memory](/reference/sdk#memory-for-builds) for the build. |

Put the fields that [choose a cache](#open-a-cache) next to `build` to use a cache other than the one
`root` configures.

### Follow progress

While a build runs, each wait returns as soon as there is something to report, in an `events` array:

| `event` | Other fields |
| --- | --- |
| `planned` | `count` more targets are going to be built. |
| `target_started` | `target` |
| `action_finished` | `target`, `name`, `succeeded`, `cached`, `exit_code`, `duration_ms` |
| `target_finished` | `target`, `succeeded`, `cached`, `duration_ms` |
| `log` | `stream`, which is `stdout` or `stderr`, and `text`. Commands that run at the same time share one log. |
| `dropped` | `count` events were lost because they came faster than you read them. |

The last `state` is `built` or `failed`. A build that is `built` has `targets`: each with its `target`
name, its `kind`, whether it was `cached`, its `action_digest`, and its `outputs`, which are paths
relative to `root` with the digest `struo_cache_get_tree_json` restores each from. One that `failed` has
a [`failure`](#handle-errors).

## Run a command

`struo_compute_submit_json` runs one command on an execution provider and caches its result. The command
receives only the inputs you pass by digest and returns only the outputs you declare.

By default, `make` runs at the action root, so it needs both `Makefile` and `src/`
there. Configure an execution provider with Make and your compiler on the worker.
From the workspace root, call `struo_cache_put_tree_json` once for each input and
use the two returned digests below. The `app` rule must write `out/app`.

```json
{
  "workspace_root": ".",
  "action": {
    "argv": ["make", "-j8", "app"],
    "env": { "PATH": "/usr/local/bin:/usr/bin:/bin" },
    "inputs": {
      "Makefile": "<digest of Makefile>",
      "src": "<digest of src/>"
    },
    "outputs": ["out/app"],
    "timeout_ms": 600000
  }
}
```

It uses the execution provider of `infrastructure` or `workspace_root`. Set `provider` to use another
infrastructure from either, or `pool` to an array of providers in order of preference. `state_root`
keeps cleanup records for remote sandboxes in a directory of your choice.

| Field of `action` | Use |
| --- | --- |
| `env`, `cwd` | Environment variables, and the directory to run in. |
| `inputs` | An object of paths to digests. |
| `outputs` | Files and directories the command produces. |
| `timeout_ms` | Milliseconds after which the command is stopped. |
| `cpus`, `memory_bytes`, `platform` | What the command needs. See [how a command is placed](/reference/sdk#how-a-single-command-is-placed). |
| `accept_undeclared_size` | Also uses providers that don't say how large their machines are. |
| `cache_policy` | `read_write` by default, `write_only`, or `off`. |

The function returns an `operation` number. The last `state` is `done`, with `action_digest`,
`placement`, `cached`, and `result`.

## Wait for an operation

Graphs and commands run in the background. Wait for one with the number its function returned:

```c
char *submitted = struo_build_submit_json(request);
/* {"status":"ok","value":{"operation":1}} */
struo_string_free(submitted);

char *state = struo_operation_wait_json("{\"operation\":1,\"timeout_ms\":250}");
/* {"status":"ok","value":{"state":"running","events":[...]}} */
struo_string_free(state);
```

| Function | Use |
| --- | --- |
| `struo_operation_wait_json` | Waits up to `timeout_ms` and returns the `state`. Call it until the state is no longer `running`. |
| `struo_operation_cancel_json` | [Stops](/reference/sdk#stop-a-build) an operation. |

Waiting doesn't block other calls, so an event loop can poll with a `timeout_ms` of zero. Struo forgets
an operation once a wait returns its outcome or you cancel it. Only one wait per operation may run at a
time.

## Handle errors

An error response has a [`kind`](/reference/sdk#error-kinds) to react to and a `message` for people. A
missing action result is a `value` of `null`, not an error.

A graph that can't be built ends in the state `failed`. Its `failure` has the same `kind` and `message`,
and the `target` at fault, when Struo knows it. For a mistake in the graph, its `code`, `attribute`, and
`repairs` say what to change.

## Action results and statistics

An action result has an exit code and digests. `stdout`, `stderr`, and `outputs` are optional:

```json
{
  "exit_code": 0,
  "stdout": "<stdout digest>",
  "outputs": { "out/app": "<output digest>" }
}
```

`struo_cache_stats_json` returns `blob_count`, `blob_bytes`, `action_count`, and `action_bytes`.

## Next steps

- [SDK reference](/reference/sdk): look up cache locations, memory limits, and error kinds.
- [Graph](/guide/graph/): learn what targets are and which kinds exist.
- [Infrastructure](/guide/infrastructure/): set up a shared cache or an execution provider.
