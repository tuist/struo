# HTTP Build Cache

Share Struo cache results across machines and CI through any HTTP or WebDAV
server that supports `GET`, `HEAD`, and `PUT`, such as `struo cache serve`.

Every machine keeps its local cache, consults the server on a local miss, and
publishes new results to it. Run Struo's own cache server, or point it at a
WebDAV server you already run.

## Capabilities

| Capability | Support |
| --- | --- |
| Shared cache | Yes |
| Remote execution | No; use [Tuist](/guide/infrastructure/tuist#run-actions-on-tuist-workers) |
| Artifact publication | No |
| Project setup | Manual [configuration](#configuration) |
| Authentication | [Bearer, basic, or OpenID Connect](#authentication) |

Cross-machine reuse is verified with `struo cache serve` and an rclone WebDAV
server. Hosted caches are unverified.

## Prerequisites

- A reachable HTTP or WebDAV server that supports `GET`, `HEAD`, and `PUT` on a
  key path, returns `Content-Length` for `GET` and `HEAD`, and makes a `PUT`
  readable only after its whole body arrives.
- Credentials with read/write access, or read-only access for untrusted jobs.

## Configuration

Name the server in the repository root `struo.toml`:

```toml
[infrastructures.build_cache]
kind = "http_cache"
url = "https://cache.example.com"
key_prefix = "struo/"

[infrastructures.build_cache.auth]
kind = "bearer"
token_env = "BUILD_CACHE_TOKEN"

[infrastructure.cache]
provider = "build_cache"
```

| Field | Meaning |
| --- | --- |
| `url` | Base URL. A URL without a scheme uses `https://`. |
| `key_prefix` | Optional path Struo writes under, such as a team or cache name. |
| `auth` | Authentication table (`kind = "bearer"`, `"basic"`, or `"oidc"`). See [authentication](#authentication). |
| `read_only` | Read the shared cache without publishing to it. |

`key_prefix` must be a relative path without `.` or `..` segments. On a WebDAV
server, Struo creates the prefix's folders with `MKCOL` the first time an
upload reports that they are missing. Struo does
not follow redirects, so configure the server's final endpoint.

The same `kind = "http_cache"` table works in `~/.config/struo/config.toml`
for a personal default, and as `[cache_provider]` with `kind = "http_cache"`
for a single workspace.

### Authentication

Configure authentication under `[infrastructures.<name>.auth]` (or inline as
`auth = { ... }`). Omit `auth` for a server that needs no credentials.

- **Bearer token:** `kind = "bearer"` with `token_env` naming an environment
  variable holding the token.
- **Basic credentials:** `kind = "basic"` with `username_env` and
  `password_env` naming environment variables holding the user name and
  password.
- **OpenID Connect:** `kind = "oidc"` to authenticate with the environment's
  short-lived workload identity token, optionally traded at an OAuth
  authorization server. Every `kind = "oidc"` field works as described in the
  [REAPI workload identity section](/guide/infrastructure/reapi#workload-identity).

The credential fields name environment variables, never their values, so tokens
stay out of configuration files. A named variable that is unset or empty means
the machine has no credential: Struo never sends an anonymous request, warns
once, and uses only the local cache.

Struo sends credentials only over HTTPS. Plain `http://` is accepted only
without credentials, or to a loopback address such as `localhost` for local
testing. Struo rejects URLs with embedded user names or passwords, queries, or
fragments.

Tokens from `bearer` and `basic` are read when the command starts. A token
that expires during a long command turns later requests into refusals. OpenID
Connect tokens are renewed before they expire.

## Usage

Run your cacheable scripts or builds as usual after configuring the binding.
Verify sharing from a second machine with an empty local cache, the same
configuration and inputs. A hit on the first machine alone can come from its
local cache.

### Run Struo as the server

`struo cache serve` runs an HTTP cache in the Struo executable. Create a
private JSON credential file containing `{"token":"<random-secret>"}`, then
start the server:

```sh
struo --memory-limit 256MiB cache serve \
  --listen 127.0.0.1:8080 \
  --data-dir /srv/struo-cache \
  --token-file /etc/struo-cache/credential.json \
  --max-size 20GiB
```

Keep the credential file readable only by the server's account. The token
authenticates every request, including reads. Configure clients with
`kind = "http_cache"`, the server URL, and
`auth = { kind = "bearer", token_env = "..." }`; omit `key_prefix`.
The server accepts Struo's versioned blob and action keys at its root.

The listener defaults to loopback. For remote access, put a TLS reverse proxy
in front of it and use HTTPS in client configuration. Binding to another
interface does not enable TLS.

Use a dedicated data directory owned by one server process. Complete objects
survive restarts; startup removes abandoned uploads. The disk budget includes
staged uploads and charges each object at least 4 KiB, rounded to 4 KiB units.
Replacing an object requires room for both the old and staged versions.
Old objects are evicted by access time. HTTP/1.1 connections stay open for
reuse unless the client requests closure. Transfers stream through bounded
buffers, reserving 128 KiB of the server's memory budget per connection,
including idle connections. Network idle timeouts are ten seconds.

This command does not provision infrastructure.

### Use a Bazel cache instead

Bazel's remote cache servers, such as bazel-remote, accept only Bazel's `ac/`
and `cas/` paths and check every upload, so they reject this provider's
layout. Use the [Bazel Remote APIs provider](/guide/infrastructure/reapi)
for them, with a `grpcs://` URL or, for an HTTP-only server, an `https://`
one.

### Use it from CI

Struo does not use a CI service's own cache storage. GitHub Actions cache
entries cannot be overwritten, are scoped to branches, are
[limited to 200 uploads per minute per repository](https://docs.github.com/en/actions/reference/limits),
and are reachable only with credentials the runner gives to actions, so Struo
does not support them. Buildkite Cache saves whole directories, and Struo has no
integration with GitLab CI or CircleCI caches. Build artifacts are not a
substitute: they belong to a run and are fetched by job, not by an action's key.

On any of these services, point Struo at an HTTP cache or an
[object storage bucket](/guide/infrastructure/object-storage) that the jobs
can reach, and pass its credentials as secrets.

### Restrict untrusted jobs

Struo verifies content against its digest, but it cannot verify that an action
result is correct, and these caches are shared across branches. Give jobs that
run untrusted code, such as pull requests from forks, read-only credentials
when the service supports them, and set `STRUO_CACHE_READ_ONLY=1` so Struo does
not publish:

```yaml
env:
  STRUO_CACHE_READ_ONLY: ${{ github.event_name == 'pull_request' && '1' || '0' }}
```

## Limits and cleanup

Struo never deletes keys from the server; configure retention there. A result
whose referenced content has been evicted is treated as a miss.

### Failures

- **Unreachable server, timeouts, `408`, `429`, and `5xx`:** the action runs
  locally and the result is kept in the local cache.
- **No credential on this machine:** when a variable that `auth` names is
  unset or empty, or no workload identity is available for `kind = "oidc"`,
  Struo warns once and uses only the local cache. Nothing is sent to the
  server, anonymously or otherwise.
- **`401` or `403`:** the command fails rather than silently running without
  the shared cache. Fix the credentials, or set `STRUO_CACHE_PROVIDER=local`
  to bypass the server for one invocation.
- **Corrupt or truncated content:** it is rejected before it enters the local
  cache, and the command reports the corruption.

Publishing is best effort. A failed upload is logged as a warning, and the
command still succeeds with its local result.

### Service requirements

- Raw responses need a `Content-Length`. Negotiated zstd downloads may use
  chunked framing; Struo checks their decoded size and digest before caching.
- A `PUT` that becomes readable before its body completes turns a hit into a
  failure, because Struo rejects the partial object.
- Content and uploads remain uncompressed. `struo cache serve` compresses large
  blob downloads with zstd when the client accepts it and the memory budget
  admits the encoder. Old clients and servers continue to use raw transfers.
- Remote reads use `GET` directly and verify its declared length. Result
  lookup checks referenced blobs not already held locally, so records with
  evicted content are treated as misses. Struo servers advertise batched
  availability checks; other servers use individual `HEAD` requests. Uploads
  check availability too, then publish missing blobs concurrently within the
  transfer, memory and staging budgets before publishing their result record.
- Isolation is whatever the server's access control provides. Use a separate
  prefix with its own credentials for each trust boundary.

Check your server against the
[HTTP cache contract](/reference/infrastructure/cache#http-cache-layout) before
adopting it.

## Next steps

- [Object Storage Cache](/guide/infrastructure/object-storage): share results
  through an S3 or Azure bucket instead.
- [Cache provider contract](/reference/infrastructure/cache): see the exact
  requests and layout Struo uses.
- [Remote Execution](/guide/infrastructure/remote-execution): run actions on
  another machine and reuse their results through this cache.
