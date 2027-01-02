# Remote Execution API cache

The Remote Execution API, or REAPI, is the protocol that Bazel uses for remote caches and workers. A cache that speaks it can store Struo's results, and people select it with [`kind = "reapi"`](/guide/infrastructure/reapi). You don't need to support execution.

Struo stores its own records through this protocol. It doesn't read or write Bazel's entries, so a cache that both tools use holds separate results for each.

A `grpc://` or `grpcs://` address uses the gRPC services below. An `http://` or `https://` address uses the [Bazel HTTP layout](#bazel-http-layout).

## Services

Implement these gRPC services from `build.bazel.remote.execution.v2`:

| Service | Methods |
| --- | --- |
| `Capabilities` | `GetCapabilities`, which reports the supported compression and batch limits. Plain transfers must work without compression. |
| `ContentAddressableStorage` | `FindMissingBlobs`, `BatchUpdateBlobs` and `BatchReadBlobs`, with SHA-256 digests and a status for each blob |
| `ActionCache` | `GetActionResult` and `UpdateActionResult`. Clients must be allowed to write. |

Larger content also needs `Read` and `Write` from `google.bytestream.ByteStream`. Support both batch and stream reads, because Struo doesn't always switch to a stream when `BatchReadBlobs` is missing.

For caching, Struo never uploads `Action` or `Command` messages and never calls `QueryWriteStatus`.

## Sign-in and instances

Struo connects to the configured `url` and sends the configured `instance_name`, which is empty by default. Every call carries the headers from the provider's `auth` table and `headers_env`:

| `auth.kind` | Header |
| --- | --- |
| `basic` | `authorization: Basic <base64 of user:password>` |
| `bearer` | `authorization: Bearer <token>` |
| `oidc` | `authorization: Bearer <token>`, with an OpenID Connect identity token for your address or an access token from the configured authorization server |

Struo replaces an `oidc` token before it expires. It also does so after `UNAUTHENTICATED` or `PERMISSION_DENIED` during remote execution, and after `401` over HTTP.

Check the token against the instance on every call. The client chooses the instance name, so the name alone must not grant access.

## Find content by Struo's digest

REAPI names content by SHA-256 and Struo by BLAKE3, so Struo stores an entry in the action cache that leads from one to the other. Your service sees ordinary entries with opaque keys.

For a Struo digest `d`, the keys are:

```text
content preimage = UTF-8("struo.blob.v1")   + byte(0) + UTF-8(hex(d))   78 bytes
action preimage  = UTF-8("struo.action.v1") + byte(0) + UTF-8(hex(d))   80 bytes
key              = {hash: hex(SHA-256(preimage)), size_bytes: len(preimage)}
```

The separator is one zero byte. Struo doesn't upload the preimage.

**A content entry** is an `ActionResult` with one output file named `blob`, whose digest is the SHA-256 and the uncompressed length of the content. The bytes are stored under that SHA-256, and Struo uploads them before the entry. Empty content needs no entry.

**An action entry** is an `ActionResult` with the exit code and the SHA-256 digests of the outputs and streams. It also carries Struo's own [result record](/reference/infrastructure/cache#content-and-action-results) in `execution_metadata.auxiliary_metadata`, with this type URL:

```text
type.googleapis.com/struo.cache.v1.ActionResult
```

The value inside that `Any` is JSON, not a protobuf message. **Return it unchanged.** Struo checks that both records agree on the exit code, output paths and streams. Without the JSON, it has to download the content to learn its own digests.

## Look up a result

A build reuses a result after one `GetActionResult` call, without asking `FindMissingBlobs` about its content. Answer `NOT_FOUND` when that content is gone, as the Remote Execution API asks.

To save requests, the lookup sets `inline_stdout` and `inline_stderr`, and lists `*` and `tuist-inline-max-bytes:32768` in `inline_output_files`. If you support the wildcard, return output files of up to 32 KiB in `contents`. Otherwise ignore it. When an answer is larger than 4 MiB, Struo asks again without inlining.

## Transfers

Struo sends content of up to 2 MiB from memory with `BatchUpdateBlobs`. Larger content, and content it reads from a file, goes through ByteStream:

```text
read:   <instance>/blobs/<sha256>/<uncompressed-size>
write:  <instance>/uploads/<upload-id>/blobs/<sha256>/<uncompressed-size>
zstd:   <instance>/uploads/<upload-id>/compressed-blobs/zstd/<sha256>/<uncompressed-size>
```

Struo uses the last form only if you report zstd support. The digest and size still describe the uncompressed bytes.

A write starts at offset zero, counts offsets in the bytes it sends, and ends with `finish_write = true`. A retry starts over with a new upload ID. Streamed reads ask for uncompressed bytes.

A batch read must return exactly one response for each requested digest, with its own status. A repeated, missing or unrelated response is a protocol error. Compress a response only with a method the request accepts. Support for compressed batches is separate from support for compressed streams.

## Status codes

| Status | When to use it |
| --- | --- |
| `NOT_FOUND` | The entry or content isn't there. In a batch read, set it on that blob and not on the whole call. |
| `UNAUTHENTICATED` | The credential is invalid |
| `PERMISSION_DENIED` | The credential is valid but has no access |
| `INVALID_ARGUMENT` | The request is malformed |
| `UNAVAILABLE` | The service can't answer right now |

## Bazel HTTP layout

With an `http://` or `https://` address, Struo uses the paths of Bazel's HTTP cache protocol:

```text
<url>/cas/<sha256-hex>   the bytes, named by their SHA-256
<url>/ac/<sha256-hex>    an ActionResult protobuf
```

Struo stores both content and its own result records under `cas/`, and the `ac/` entry leads to them. The entry's name is the SHA-256 of `struo.http.v1`, a zero byte and the Struo key. It is an `ActionResult` with one output file named `value`, whose digest is the SHA-256 and size of the stored bytes.

To read, Struo gets the `ac/` entry, then the `cas/` object it names, and checks the length and Struo's digest. If either is missing, that is a miss. To write, it stores the `cas/` object first, so an entry never points to bytes that aren't there. Your server checks the SHA-256 names on upload.

Status codes mean the same as in the [HTTP cache protocol](/reference/infrastructure/cache/http#status-codes), except that a `409` on upload is an error. Struo doesn't check entries in batches or ask for zstd with this layout.
