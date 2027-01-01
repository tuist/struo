# Cache Provider Contract

A cache service stores content and maps action keys to results. It does not
run builds or need worker machines, machine images, or an execution API.
Start with the [provider guide](/reference/infrastructure/providers) for the
integration steps.

The service behavior below applies to any cache integration. The
[REAPI transport](#existing-reapi-transport) describes compatibility with the
current Tuist adapter, not a mandatory protocol for a new adapter.

## Provider-Neutral Operations

Your service must support:

- **Store content:** accept bytes addressed by digest. Repeating or
  concurrently uploading the same content must be safe. Do not expose an
  incomplete upload as a stored blob or accept bytes that do not match the
  declared digest.
- **Read content:** return the exact stored bytes or confirmed absence.
- **Check availability:** report which requested blobs are missing. A
  failed or unauthorized request is not evidence that content is missing.
- **Store a result:** retain an action key, exit code, and references to
  output and captured-stream blobs. The adapter uploads referenced content
  before publishing the result.
- **Look up a result:** return the stored record or confirmed absence.
  Scripts and single commands check that the content a remote record names still
  exists before they reuse it. Builds skip that check to save requests, and run
  the work again when the content is missing once they need it.

Action keys are opaque to the service. Struo decides whether an action can
reuse a result; the cache does not recompute keys or interpret build rules.

## Content and Action Results

Struo uses BLAKE3-256 digests, serialized in JSON as 64 lowercase hexadecimal
characters. The existing REAPI transport uses SHA-256 and maps between the
two formats as described below.

The native action result contains:

- **`exit_code`:** signed 32-bit process status; `-1` represents a signalled
  process. Preserve the value, including nonzero codes.
- **`stdout`, `stderr`:** optional Struo digests of captured stream blobs,
  omitted when absent.
- **`outputs`:** map of workspace-relative paths to Struo digests of captured
  output values, omitted when empty.

In object storage and HTTP caches, the JSON record can also have `inline_blobs`, a
map of Struo digests to the Base64 of small blobs, which saves requests for them. A
blob is inlined up to 32 KiB, and a record up to 40 KiB in total.

Store output values as opaque bytes. Struo handles directories, executable
modes, and symlinks; the cache must not extract or rewrite them. Digests
identify uncompressed content, independent of compression used for storage
or transfer.

## Object Storage Layout

The [object storage provider](/guide/infrastructure/object-storage) needs no
service-side code. It writes plain objects under the configured prefix:

```text
<prefix>/v2/cas/<struo-digest-hex>   header, then the blob as one zstd stream
<prefix>/v2/ac/<action-digest-hex>   native action result as JSON
<prefix>/v2/ac-bundle/<hex>         several action results, to save requests
```

A build reads one bundle when it starts and writes it when it ends. Bundles are an
optimization of at most 8 MiB each: a missing one only costs more requests.

A blob object starts with a 26-byte header: the 17 bytes
`struo.cas.zstd.v1` followed by a NUL byte, then the blob's uncompressed length as
an unsigned 64-bit little-endian integer. The rest of the object is a zstd
stream that decodes to exactly that many bytes, with a window of at most
8 MiB. Struo reads the header with a ranged read to learn a blob's size, and
decodes the stream as it downloads, so a restore transfers compressed bytes.
An object without the header is corrupt, not a miss.

The action result JSON is the native record described above. Struo uploads
every referenced blob before the record, and verifies each downloaded blob's size
and BLAKE3 digest before it enters the local cache. A missing object is the only miss;
authentication and permission errors are refusals, and other failures after
retries are outages. `v2` versions the layout, so a later incompatible layout
uses a new namespace instead of reinterpreting existing objects. Struo no
longer reads the uncompressed `v1` layout; a bucket written by an older
release starts cold under `v2`.
Credentials come from the client environment, never from the record or the
key: the AWS SDK credential chain for S3, including `~/.aws` profiles and SSO
sessions, and each service's standard environment variables and ambient
identity for Azure Blob Storage.

Object storage and HTTP cache action records are limited to 16 MiB of JSON.
Struo keeps larger results locally without publishing their records, so a
fresh client sees a miss rather than an unreadable cache entry.

## HTTP Cache Layout

For ordinary results, the [HTTP cache provider](/guide/infrastructure/http-cache)
needs only plain key storage. Each key is one path segment
appended to the configured URL and key prefix:

```text
<url>/<key_prefix>v1.cas.<struo-digest-hex>   exact uncompressed blob bytes
<url>/<key_prefix>v1.ac.<action-digest-hex>   native action result as JSON
<url>/<key_prefix>v1.ac-bundle.<hex>          several action results, to save requests
```

Accept all three names if your server checks them. Bundles work as they do in
[object storage](#object-storage-layout).

The server must answer:

- **`GET`:** `200` with the exact stored bytes and a `Content-Length`, or
  `404` when the key is absent.
- **`HEAD`:** `200` with the stored length in `Content-Length`, or `404`.
- **`PUT`:** any `2xx` once the whole body is stored. Never make a partial
  body readable. On `409`, Struo sends a `HEAD`; an object of the same length
  counts as stored, because content keys are immutable. Otherwise it creates
  each folder of the key prefix with WebDAV `MKCOL` and retries the `PUT` once.

For [retained answers](#retained-answers), `struo cache serve` advertises
`X-Struo-Create: 1` on action `GET` responses, including `404` misses. Struo
sends `POST` with `If-None-Match: *` to the action key. The server atomically
creates the record and returns `204`, or leaves an existing record untouched
and returns `412`. In both cases Struo reads back the stored answer. It never
retries a create as a `PUT`.

Blob downloads advertise `Accept-Encoding: zstd`. Servers may return raw bytes
as before, or a zstd stream with `Content-Encoding: zstd`. In an encoded
response, `Content-Length`, when present, describes the compressed body;
`X-Struo-Uncompressed-Length` describes the decoded byte count. If the latter
header is absent, Struo obtains the decoded size with an identity `HEAD`.
Encoded responses may use chunked transfer framing. Decoded size and BLAKE3
verification still apply, and zstd decoding rejects windows larger than 8 MiB.
Servers that vary the response encoding must send `Vary: Accept-Encoding`.

`HEAD`, uploads, and action record downloads request identity encoding. The
stored v1 values remain uncompressed; compression changes only the download
representation, not keys, digests, or the stored format. Clients that do not
request zstd continue to receive raw responses.

`401` and `403` are refusals. `408`, `429`, `5xx`, and connection failures are
outages. Any other status is a protocol error. Ordering and verification match
the object storage layout above.

### Bazel layout

A [`reapi` provider](/guide/infrastructure/reapi#bazel-http-caches) with an
`http://` or `https://` URL uses the paths of Bazel's HTTP remote cache
protocol under that URL instead:

```text
<url>/cas/<sha256-hex>   value bytes, named by their SHA-256
<url>/ac/<sha256-hex>    REAPI ActionResult protobuf
```

Every Struo value, blob or action record, is stored at `cas/` under the
SHA-256 of its bytes. The `ac/` path for a Struo key is the SHA-256 of
`struo.http.v1`, a zero byte, and the key. Its `ActionResult` holds one
output file named `value` whose digest is the value's SHA-256 and size. A
lookup reads the `ac/` entry, then `GET`s the named `cas/` object and checks
its length against the entry; the usual Struo digest checks follow. The server
verifies SHA-256 names on upload. A missing `ac/`
entry or `cas/` object is a miss.

Uploads write the `cas/` object first and the `ac/` entry last, so a reader
never sees an entry whose value is not yet stored. Status handling matches the
Struo layout, except that a `409` on upload is an error. Credentials come from the
provider's `auth` table (`bearer`, `basic`, or `oidc`) and `headers_env`. Batched
availability and zstd downloads are not used, and Struo does not send Bazel's own
action keys, so its entries never answer Bazel builds.

### Optional batched availability

A server can advertise `X-Struo-Head-Many: 1` on a normal response. Once
advertised, clients may send a `HEAD` to the first key's ordinary URL with
`X-Struo-Head-Keys` containing up to 64 comma-separated versioned keys, such as
`v1.cas.<digest>,v1.cas.<digest>`. Keys are relative to the configured cache
namespace, not arbitrary URLs. Each key must satisfy the ordinary key rules.

The authenticated batch response is `200` with `Content-Length: 0`, no body,
and `X-Struo-Head-Sizes` listing the corresponding uncompressed sizes in
request order. A dash (`-`) denotes absence; `0` denotes a present empty
object. Repeated keys retain their positions. Struo's server bounds and
validates the entire batch before looking up any keys, and returns
`Cache-Control: no-store` to prevent stale availability responses.

Clients never assume availability from an earlier check. A malformed size or
wrong result count is a protocol error, not a miss. If a server that previously
advertised batching stops returning the sizes header on an otherwise ordinary
successful or missing-key response, clients retry with individual `HEAD`s.
Authentication failures and outages remain errors. Servers without the
advertisement receive only ordinary requests, with no capability probe.

Each wire batch reserves one transfer slot. Without batch support, individual
checks acquire and release their own slots, so a slow response does not retain
the slots of checks that already completed. A negotiated batch that falls back
to ordinary requests runs those requests serially within its reserved slot.

### Struo's HTTP server

`struo cache serve` implements these HTTP operations at the URL root with
bearer authentication. It stores opaque keys and bytes; clients verify content
digests when restoring blobs. It does not implement REAPI or execute actions.
HTTP/1.1 connections support keep-alive. Each connection reserves 128 KiB
from the server's memory budget and closes after ten seconds of network
inactivity. `Connection: close` requests and rejected requests close immediately
after the response.

For clients accepting zstd, it streams blob downloads of at least 64 KiB using
zstd level 3 and chunked framing, with `X-Struo-Uncompressed-Length`. Compression
reserves 32 MiB from the server's transfer memory budget and falls back to raw
responses immediately when the budget cannot admit the encoder. It does not
buffer whole blobs or create compressed copies on disk.
See [running the server](/guide/infrastructure/http-cache#run-struo-as-the-server)
for credentials, TLS, disk budgets, and restart behavior.

## Existing REAPI Transport

Tuist and generic `kind = "reapi"` services with a `grpc://` or `grpcs://`
URL share this transport. A `reapi` URL with `https://` or `http://` uses the
[Bazel layout](#bazel-layout) of the HTTP cache instead. A service
must implement the following gRPC REAPI v2 storage services in the
`build.bazel.remote.execution.v2` package:

- **`Capabilities.GetCapabilities`:** advertise supported compression and
  batch limits. Identity transfers must work without compression support.
- **`ContentAddressableStorage`:** `FindMissingBlobs`, `BatchUpdateBlobs`, and
  `BatchReadBlobs`, using SHA-256 content digests and per-blob statuses.
- **`ActionCache`:** `GetActionResult` and `UpdateActionResult`, storing both
  Struo result records and BLAKE3-to-SHA-256 mappings.

Also implement `google.bytestream.ByteStream.Read` and `Write` for larger
content and file-backed uploads. Support both batch and streaming reads;
not every Struo read path falls back when `BatchReadBlobs` is unimplemented.

No REAPI execution service is required for caching. Struo does not upload REAPI
`Action` or `Command` messages or call `QueryWriteStatus` in this cache
transport.

### Discovery and tenant isolation

A `kind = "reapi"` service has no discovery: Struo connects to its configured
`url`, sends its configured `instance_name` (empty by default), and attaches
the headers its `auth` table and `headers_env` produce to every call. Basic
credentials travel as `authorization: Basic <base64 of user:password>`.
With `auth.kind = "oidc"`, the call carries `authorization: Bearer` with
either an OpenID Connect identity token for the service's address or an access
token from the configured authorization server. Struo mints a new one before
it expires, and after the service answers `UNAUTHENTICATED` or
`PERMISSION_DENIED` during remote execution, or `401` over HTTP.

For Tuist, the control plane receives:

```http
GET /api/cache/endpoints?account_handle=acme
Authorization: Bearer <token>
x-tuist-feature-flags: kura
```

It returns JSON such as:

```json
{"endpoints":["https://cache.example.com"]}
```

`Cache-Control: max-age` controls persisted discovery freshness; the default
is one hour. Unreachable discovery can reuse a stale answer, but refused or
malformed discovery is not treated as absence. `TUIST_CACHE_ENDPOINT`
overrides discovery only, not authentication, namespace, or serialization.

Every gRPC call carries `authorization: Bearer <token>` and
`x-tuist-account-handle: <account>`. The REAPI `instance_name` is the project
handle, or `default` when no project is set. The account is not prefixed to
`instance_name`. Authorize the token against both account metadata and the
instance; never trust those caller-selected strings as authorization.

Struo resolves `TUIST_TOKEN` or a stored developer/CI session. See
[Tuist authentication](/guide/infrastructure/tuist#authenticate-automation).
A new adapter can use its own discovery and credential flow; it does not
need to copy Tuist's control-plane routes.

### Digest mappings

For a Struo digest `d`, use its lowercase hex text. The adapter constructs two
synthetic REAPI action-cache keys:

```text
blob preimage   = UTF-8("struo.blob.v1")   + byte(0) + UTF-8(hex(d))
action preimage = UTF-8("struo.action.v1") + byte(0) + UTF-8(hex(d))
mapping key    = {hash: hex(SHA-256(preimage)), size_bytes: len(preimage)}
```

The blob preimage is 78 bytes; the action preimage is 80 bytes. The separator
is one NUL byte, not the two characters `\` and `0`. These keys are opaque
action-cache keys; the preimage is not uploaded as a REAPI action.

The blob mapping is a REAPI `ActionResult` with an `output_files` entry named
`blob` whose digest is the SHA-256 and uncompressed byte length of the content.
The actual bytes live in the remote CAS under that SHA-256 digest. Publish the
bytes before the mapping. The empty blob is available locally without a
remote mapping.

The action mapping holds a REAPI `ActionResult` with the exit code, stream
digests, and output-file digests translated to SHA-256. It also preserves the
native result as JSON bytes in
`execution_metadata.auxiliary_metadata`, with `Any.type_url` equal to
`type.googleapis.com/struo.cache.v1.ActionResult`. Despite the `Any` wrapper,
its value is JSON, not a serialized protobuf message.

Preserve this auxiliary metadata unchanged, including its JSON encoding.
Struo checks that the native and REAPI records agree on exit code, output
paths, and stream presence. Older records without native metadata require
fetching content to recover the Struo digests.

A build reuses a result after this one `GetActionResult` call. It does not
call `FindMissingBlobs` for the content the result names, so answer with
`NOT_FOUND` when that content is gone, as the Remote Execution API asks. The
lookup sets `inline_stdout` and `inline_stderr`, and lists `*` and
`tuist-inline-max-bytes:32768` in `inline_output_files`. A service that
understands the wildcard returns output files up to 32 KiB in `contents`;
others ignore it. Struo stores inlined bytes only when they match the native
digest, and repeats the lookup without inlining when the answer exceeds the
4 MiB response limit.

### Transfer behavior

Small in-memory uploads use `BatchUpdateBlobs` up to 2 MiB; larger or
file-backed uploads use ByteStream. Uncompressed ByteStream resources are:

```text
read:  <instance>/blobs/<sha256>/<uncompressed-size>
write: <instance>/uploads/<upload-id>/blobs/<sha256>/<uncompressed-size>
```

ByteStream reads request uncompressed bytes. If advertised by the service,
Struo can upload Zstandard-compressed content using
`<instance>/uploads/<upload-id>/compressed-blobs/zstd/<sha256>/<uncompressed-size>`.
The digest and size still describe uncompressed bytes. Writes begin at offset
zero, use byte offsets in the transmitted data, and finish with
`finish_write = true`. Retries use a fresh upload id and restart rather than
resume the transfer.

Batch reads must return exactly one response per requested digest, with a
per-blob status. Duplicate, missing, or unrelated responses are protocol
errors. Return only a compressor accepted by the request; Zstandard batch
support is negotiated separately from ByteStream compression support.

## Failure and Retention

- **Missing data:** use `NOT_FOUND` only for absent entries or blobs.
  `FindMissingBlobs` lists absent digests; batch reads report absence in the
  individual blob's status, not as an RPC-wide `NOT_FOUND`.
- **Failed requests:** use `UNAUTHENTICATED` for invalid credentials,
  `PERMISSION_DENIED` for denied access, `INVALID_ARGUMENT` for invalid
  requests, and `UNAVAILABLE` for temporary service outages. Never disguise
  these failures as misses.
- **Eviction:** the service may evict content at any time. When a build finds that
  the content of a result is gone, Struo runs the action that produced it again. The
  build can still report that action as a cache hit, with a warning. A REAPI
  service should answer a lookup with `NOT_FOUND` when the content is gone.
- **Service policy:** enforce tenant isolation, quotas, and retention on the
  server. Struo's local cleanup and forget operations do not delete remote
  entries. Keep credentials out of logs.

## Retained Answers

A registry lookup can give a different answer tomorrow, so Struo keeps the first
answer in the cache and reuses it until you change the refresh setting of the
target that owns the dependencies. That setting is `metadata_refresh` for Cargo,
Go, Mix and Gradle, and `dependency_refresh_identity` for Swift packages. Native
Cargo and Go builds depend on retained answers.

| Cache | When several machines store the first answer at the same moment |
| --- | --- |
| Local, `struo cache serve` with create support, or object storage with conditional writes | One answer wins and every machine uses it |
| Tuist and other REAPI services | Each machine can finish that build with its own answer. Later lookups all use the last one stored |
| HTTP without `X-Struo-Create: 1` | Struo refuses the lookup |

`UpdateActionResult` can only overwrite, so Struo looks for an answer first,
stores one only when there is none, and then reads back what the service holds.
A read-only cache reuses stored answers and refuses to store new ones. When the
service is unreachable the lookup fails, because a local answer could differ
from the shared one.

If the service evicts the whole answer, the next lookup asks the registry again
and can get a newer one. If it evicts only the content, Struo fails and names
`refresh_identity`; change the refresh setting above to look it up again. A
lockfile keeps selected versions fixed in both cases.

## Struo Adapter Responsibilities

These are client responsibilities, not extra server APIs:

- Keep a local cache and consult it first. Verify downloaded sizes and hashes
  before accepting content locally, and bound transfer memory and temporary
  storage with Struo's shared transfer budget.
- Upload content before its mappings and action result. Make retries safe;
  the current adapter retries some transient failures within a bounded budget.
- Preserve failure categories. Struo may execute locally when the cache is
  unavailable, but does not treat refused access, bad configuration, invalid
  responses, or corruption as ordinary misses.
- Tell a machine with no credential apart from a rejected one. When no
  credential is configured or found on the machine, or its sign-in session has
  expired, Struo warns once and uses only the local cache; work that needs the
  service, such as remote execution, still fails. A credential the service
  rejects remains a failure. An adapter reports the missing credential, and
  Struo applies the same fallback to every provider that does.

Remote writes are currently best-effort after local storage succeeds.
Standalone streams larger than 8 MiB are kept local until needed by action
result publication. A successful local write therefore does not prove the
service received anything; verify it from an independent reader.

## Acceptance Checks

Run these checks against your service through the Struo adapter, using
disposable data and two clients with separate local caches. Start with the
[guide's remote-reuse check](/reference/infrastructure/providers#validate-a-cache-without-a-local-false-positive),
then deliberately exercise failures:

1. **Remote reuse:** publish a result on the first client, then retrieve it
   from an empty local cache on the second. Exit code, captured streams, and
   output bytes must match exactly, including optional or empty values.
2. **Eviction:** delete a blob that a result names, then build from a fresh local
   cache. Struo must run the action again and produce the same outputs. An
   incomplete restoration must not count as success.
3. **Failure classification:** compare an absent entry, a stopped service,
   rejected credentials, and denied permissions. Only confirmed absence is
   an ordinary miss; outages and refused access remain distinct failures.
4. **Interrupted and repeated writes:** interrupt a blob upload or result
   publication, then retry. Partial blobs must not be readable, and retrying
   or concurrently writing identical content must remain safe. A second
   client must retrieve a complete result after publication succeeds.
5. **Transfer integrity:** test small and large blobs, identity and negotiated
   compression, truncated data, incorrect hashes, and wrong sizes. The client
   must restore exact bytes or reject the transfer without accepting corrupt
   content locally. Memory and staging must stay within configured budgets.
6. **Tenant isolation:** use the same project handle in different accounts.
   Neither token may read or overwrite the other's entries. Repeat with a
   token lacking access to another project in its own account.
