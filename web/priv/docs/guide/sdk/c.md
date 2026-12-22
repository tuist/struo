# C SDK

Use `libstruo` and `struo.h` to store blobs and action results in a Struo cache
from C or any language with a C foreign-function interface, using JSON requests.

If you use Rust, Swift, Ruby, or JavaScript, choose that SDK instead. To run scripts
or build targets, use the [command line](/reference/cli/). See the
[SDK overview](/guide/sdk/) to compare languages.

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
[default local cache](/guide/sdk/#choose-a-cache). Add at most one of these
optional fields to any cache request:

| Field | Use |
| --- | --- |
| `local_cache_root` | Opens an isolated local cache at this path. |
| `workspace_root` | Opens the cache the command line uses for this workspace. |

`struo_version` returns the linked Struo version.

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
{ "status": "error", "message": "..." }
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

## Run actions remotely

You can run a command on an execution provider and cache its result. The
[Rust SDK](/guide/sdk/rust#run-actions-remotely) explains how Struo chooses a
provider. Store inputs with
`struo_cache_put_tree_json`, submit the action, then wait for it:

```c
char *submitted = struo_compute_submit_json(
    "{\"workspace_root\":\".\",\"action\":{"
    "\"argv\":[\"make\",\"kernel\"],"
    "\"inputs\":{\"src\":\"<digest from struo_cache_put_tree_json>\"},"
    "\"outputs\":[\"out/vmlinux\"],\"timeout_ms\":600000}}");
/* {"status":"ok","value":{"operation":1}} */
struo_string_free(submitted);

char *state = struo_operation_wait_json("{\"operation\":1,\"timeout_ms\":250}");
/* "state" is "running", "done", or "cancelled" */
struo_string_free(state);
```

| Function | Use |
| --- | --- |
| `struo_cache_put_tree_json` | Stores the file or directory at `path` and returns the digest an input takes. |
| `struo_cache_get_tree_json` | Restores the file or directory stored under `digest` at `path`, such as an action output. |
| `struo_compute_submit_json` | Starts an action and returns its `operation` number. |
| `struo_operation_wait_json` | Waits up to `timeout_ms` and returns `running`, `done` with `action_digest`, `placement`, `cached`, and `result`, or `cancelled`. A failed action returns an error response. |
| `struo_operation_cancel_json` | Stops an operation. |

The `action` object takes `argv`, `env`, `cwd`, `inputs` (paths to digests),
`outputs`, `cpus`, `memory_bytes`, `timeout_ms`, `platform` (such as
`linux/aarch64`), `cache_policy` (`read_write`, `write_only`, or `off`), and
`accept_undeclared_size`. Without a `pool` array of providers, the request
uses the execution provider of `workspace_root`, or the infrastructure named
by `provider`. `state_root` keeps cleanup records for remote sandboxes under
a directory of your choice.

Waiting does not block other calls, so an event loop can poll with a short
timeout. An operation is forgotten once a wait returns its outcome or it is
cancelled, and only one wait per operation may run at a time.

## Errors and types

Failures, including invalid JSON, invalid digests, and cache errors, return the
error response shape with a `message`. A missing action result returns `null`
as the `value`; a remote service that cannot answer returns an error instead.
See [misses, failures, and integrity](/guide/sdk/#misses-failures-and-integrity).

An action result uses snake case. `stdout`, `stderr`, and `outputs` are
optional:

```json
{
  "exit_code": 0,
  "stdout": "<stdout digest>",
  "outputs": { "out/app": "<output digest>" }
}
```

`struo_cache_stats_json` returns `blob_count`, `blob_bytes`, `action_count`,
and `action_bytes`.

## Next steps

- [SDK overview](/guide/sdk/): understand cache selection, retries, and
  transfer budgets shared by every SDK.
- [Swift SDK](/guide/sdk/swift): use a typed async wrapper over this library
  on Apple platforms.
- [Infrastructure](/guide/infrastructure/): configure the remote cache that
  `workspace_root` resolves.
