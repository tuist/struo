# Remote cache contract

A cache service keeps two things for Struo: the files that work produced, and a record of each piece of work that finished. With both, a second computer can restore a result instead of repeating the work. The service stores bytes and gives them back. It doesn't run anything, compute keys or read the files.

This page says what every cache must do, whichever protocol it speaks. Struo already speaks three, and each has its own page:

- [HTTP cache protocol](/reference/infrastructure/cache/http), for a web server that can store and return files
- [Object storage layout](/reference/infrastructure/cache/object-storage), for S3 and Azure Blob Storage
- [Remote Execution API cache](/reference/infrastructure/cache/reapi), for services that speak the protocol Bazel uses

If you haven't chosen yet, start with [Building a provider](/reference/infrastructure/providers).

## Operations

| Operation | What the service does |
| --- | --- |
| Store content | Accepts bytes named by their digest. Storing the same bytes twice, or from two computers at once, is safe. An unfinished upload is never readable. A service that can check digests refuses bytes that don't match. |
| Read content | Returns exactly the stored bytes, or says that they aren't there. |
| Find missing content | Says which of the named files are missing. |
| Store a result | Keeps the action key with its exit code and the digests of its output and log files. |
| Look up a result | Returns the stored record, or says that there is none. |

Scripts and single commands check that the files a result names still exist before they reuse it. Builds skip that check to save requests. When a build later needs a file that is gone, it runs the work again.

## Content and action results

Struo names content by its BLAKE3-256 digest, written in JSON as 64 lowercase hexadecimal characters. The digest always describes the uncompressed bytes, however you store or send them.

A result is a JSON record:

| Field | Value |
| --- | --- |
| `exit_code` | The command's exit status as a signed 32-bit number. `-1` means a signal ended it. Return it unchanged, also when it isn't zero. |
| `stdout`, `stderr` | Digests of the captured streams. Left out when there are none. |
| `outputs` | A map from each output's path in the workspace to the digest of its content. Left out when empty. |
| `inline_blobs` | In object storage and HTTP caches only: a map from digests to small files in Base64, which saves requests. Each file is at most 32 KiB, and the whole record at most 40 KiB with them. |

Treat content as opaque bytes. Struo packs files, directories and symbolic links in a format of its own, so the stored bytes differ from the file they came from. The service must not unpack or rewrite them.

## Failures

Struo does the work again after a miss. It must not mistake an outage or a refused credential for one, so each needs its own answer:

| What happened | What it means to Struo |
| --- | --- |
| The entry or file isn't there | A miss. Struo does the work. |
| The credential is invalid, or access is denied | A refusal, which Struo reports. |
| The service can't answer right now | An outage. Struo can retry. A build then goes on without the shared cache. |
| The bytes don't match their digest or size | Damaged content, which Struo rejects. |

Each protocol page lists its status codes.

You may delete content at any time. When a build finds that the files of a result are gone, Struo runs that action again. The build can still report the action as a cache hit, with a warning.

Enforce accounts, quotas and retention in the service. Cleaning a local cache deletes nothing from yours. Keep credentials out of your logs.

## Retained answers

A package registry can answer the same question differently tomorrow. Struo therefore stores the first answer in the cache, and everyone reuses it until you change the refresh setting of the target that owns the dependencies. That setting is `metadata_refresh` for Cargo, Go, Mix and Gradle, and `dependency_refresh_identity` for Swift packages. Native Cargo and Go builds depend on retained answers.

| Cache | When several machines store the first answer at the same moment |
| --- | --- |
| Local, `struo cache serve` with create support, or object storage with conditional writes | One answer wins and every machine uses it |
| Remote Execution API services, and Tuist | Each machine can finish that build with its own answer. Later lookups all use the last one stored |
| HTTP without `X-Struo-Create: 1` | Struo refuses the lookup |

A cache that you can only read from still supplies stored answers, but Struo can't store new ones there. When the service can't be reached, the lookup fails, because a local answer could differ from the shared one.

If the service deletes the whole answer, the next lookup asks the registry again and can get a newer one. If it deletes only the content, Struo fails and names `refresh_identity`. Change the refresh setting above to ask again. A lockfile keeps the selected versions fixed in both cases.

## Struo adapter responsibilities

These rules are for an [adapter](/reference/infrastructure/providers#implement-the-adapter-and-service-together), the part of Struo that calls your service. The service itself doesn't have to follow them.

- Look in the local cache first. Check the size and digest of downloaded content before saving it there, and stay within Struo's shared transfer budget.
- Upload content before the result that names it, and make retries safe.
- Report a miss, a refusal, an outage and damaged content as different things.
- Tell a computer with no credential apart from one whose credential was rejected. When there is no credential, or the sign-in has expired, Struo warns once and uses only the local cache. Work that needs the service, such as remote execution, still fails. A rejected credential is always a failure.

A build succeeds even when an upload fails, because the local result is already stored. Separate log files larger than 8 MiB stay local until a result needs them. To know that the service received something, read it from a second computer.

## Acceptance checks

Run these through Struo with data you can throw away and two computers, or two empty local caches. Start with the [check from a second computer](/reference/infrastructure/providers#test-the-cache-from-a-second-computer), then cause each failure on purpose.

| Check | Do this | Expect |
| --- | --- | --- |
| Reuse | Store a result from the first computer and read it from the second | The exit code, logs and outputs are identical, also when some are empty or absent |
| Deletion | Delete a file over 32 KiB that a result names, then build with an empty local cache. Smaller files can arrive inside the result | Struo runs the action again and produces the same outputs |
| Failures | Try a missing entry, a stopped service, a rejected credential and a denied permission | Only the missing entry counts as a miss |
| Interrupted uploads | Stop an upload halfway, then retry, also from two computers at once | No partial file is readable, and the retry leaves a complete result |
| Damaged content | Return truncated data, a wrong digest and a wrong size, for small and large files, with and without compression | Struo rejects each one and saves nothing from it locally |
| Separate accounts | Use the same project name in two accounts, and a token without access to one project | Neither account can read or overwrite the other's entries |
