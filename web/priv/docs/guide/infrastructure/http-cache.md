# HTTP Build Cache

If your laptop keeps rebuilding what CI just built, share the results through an HTTP server you control. Try `struo cache serve` on your own computer before connecting other machines.

Anyone with the built-in server's token can write to the cache. Use separate servers or a server with finer permissions if some users should only read results.

::: cards
- checkup_list [Review an HTTP cache setup](/reference/infrastructure/cache#http-cache-layout): Check authentication, isolation, and failure behavior locally.

  Read https://struo.run/docs-markdown/guide/infrastructure/http-cache for the exact steps. Review this project's HTTP cache configuration and draft local-only corrections. Use a loopback placeholder URL and dummy credentials, keep changes local and reversible, and do not use real secrets, make remote writes, or provision infrastructure. Verify the declared URL, authentication variable names, and read-only policy against the documented contract. If a safe local server test is possible, use a disposable data directory and show authenticated access and a rejected request without its dummy token; otherwise report those checks as unverified. Do not contact an existing cache.
:::

<!-- reference -->

Run the server built into Struo, or use a WebDAV or HTTP file server you already have. Every computer keeps its [local cache](/guide/concepts#cache). When a result isn't there, Struo asks the server before doing the work, and uploads what it finishes.

## Capabilities

| Capability | Support |
| --- | --- |
| Shared cache | Yes |
| Remote execution | No; choose a [provider that runs actions](/guide/infrastructure/#available-providers) |
| Artifact publication | No |
| Project setup | Manual [configuration](#configuration) |
| Authentication | [Bearer, basic, or OpenID Connect](#authentication) |

## Prerequisites

- A server your computers and CI can reach. To start one, see
  [Run Struo as the server](#run-struo-as-the-server).
- Credentials that can read and write, and read-only ones for jobs that run
  untrusted code.

A server other than Struo's must support `GET`, `HEAD`, and `PUT`, return
`Content-Length` for `GET` and `HEAD`, and make an upload readable only after all
of it has arrived. Struo is tested with its own server and an rclone WebDAV
server. Check any other server against the
[HTTP cache contract](/reference/infrastructure/cache#http-cache-layout) before
you rely on it.

If your build [retains dependency answers](/reference/infrastructure/cache#retained-answers),
upgrade both Struo and `struo cache serve`. A proxy must forward `POST` and
preserve the `X-Struo-Create` response header, including on `404` responses.
Struo refuses these lookups on servers that only support ordinary uploads.

## Configuration

Describe the server in the `struo.star` at the root of your repository, then
select it as the cache:

```starlark
infrastructure(
    name = "build_cache",
    kind = "http_cache",
    url = "https://cache.example.com",
    auth = {"kind": "bearer", "token_env": "BUILD_CACHE_TOKEN"},
)

use_infrastructure(cache = {"provider": "build_cache"})
```

`build_cache` is a name you choose. `token_env` names the environment variable
that holds the token.

| Field | Meaning |
| --- | --- |
| `url` | The server's final address, because Struo does not follow redirects. A URL without a scheme uses `https://`. |
| `key_prefix` | Optional path to store results under, such as `struo/`. It can't contain `.` or `..` segments. Leave it out for Struo's own server. |
| `auth` | How to sign in. See [authentication](#authentication). |
| `read_only` | Set to `True` to read shared results without publishing any. |

To use the same server for all your projects,
[describe it for yourself](/guide/infrastructure/#use-one-provider-for-all-your-projects)
instead.

### Authentication

Configure authentication with the `auth` argument. Omit `auth` for a server that needs no credentials.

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

Run your scripts and builds as usual. To check that sharing works, run the same
work on a second computer that has never built it. It should report a cache hit.
A hit on the first computer can come from its own local cache.

### Run Struo as the server

Create a JSON file that holds the token, readable only by the account that runs
the server:

```json
{"token":"<random-secret>"}
```

Start the server:

```sh
struo --memory-limit 256MiB cache serve \
  --listen 127.0.0.1:8080 \
  --data-dir /srv/struo-cache \
  --token-file /etc/struo-cache/credential.json \
  --max-size 20GiB
```

Every request needs the token, including reads. Clients use the server's address
as `url` and the `bearer` settings above, without `key_prefix`.

The server listens only on its own machine and does not encrypt traffic. To reach
it from other machines, put a proxy with TLS in front of it and use the proxy's
`https://` address in `struo.star`.

Give each server process its own data directory. Stored results survive a
restart. When the directory reaches `--max-size`, the server removes the results
that haven't been used for the longest time. Each open connection reserves
128 KiB of `--memory-limit`, so raise the limit when many machines connect.

### Use a Bazel cache instead

Servers made for Bazel, such as bazel-remote, reject this provider's requests.
Use the [Bazel Remote Execution API](/guide/infrastructure/reapi) settings for
them, with a `grpcs://` URL or, for an HTTP-only server, an `https://` one.

### Use it from CI

Add the token as a CI secret and pass it to the job as `BUILD_CACHE_TOKEN`.
[Use Struo in CI](/guide/ci) covers workflow commands and cache access policy.

Struo can't store results in a CI service's own cache or build artifacts. Use an HTTP cache or a
[storage bucket](/guide/infrastructure/object-storage) that the jobs can reach.

### Restrict untrusted jobs

Anyone who can write to the cache decides what others restore from it, and all
branches share it. Give jobs that run untrusted code, such as pull requests from
forks, read-only credentials when the server supports them. Also set
`STRUO_CACHE_READ_ONLY=1`, so Struo doesn't publish:

```yaml
env:
  STRUO_CACHE_READ_ONLY: ${{ github.event_name == 'pull_request' && '1' || '0' }}
```

Struo's own server has one token, which can always write. To keep teams or trust
levels apart, use separate servers, or on another server a separate `key_prefix`
with its own credentials.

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

## Cleanup

Struo never deletes results from a server, so set up retention there. Struo's own
server does it for you with `--max-size`. Deleting old results is safe: Struo
runs the action again when a result is gone.

## Next steps

- [Use Struo in CI](/guide/ci): pass the credentials to your jobs.
- [Object Storage Cache](/guide/infrastructure/object-storage): share results
  through a storage bucket, without a server.
- [Cache provider contract](/reference/infrastructure/cache): see the exact
  requests a server must answer.
