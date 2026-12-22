# Bazel Remote Execution API

Use any service that speaks the Bazel
[Remote Execution API](https://github.com/bazelbuild/remote-apis) (REAPI) as
Struo's shared cache, its remote execution fleet, or both. Examples include
bazel-remote, NativeLink, Kura, BuildBuddy, EngFlow, Buildbarn, and Buildfarm.
Like Bazel's `--remote_cache`, the same provider also accepts a Bazel
[HTTP cache](#bazel-http-caches) URL.

Every machine keeps its local cache, consults the service on a local miss, and
publishes new results to it. With execution enabled, Struo uploads only the
inputs the service's CAS is missing, runs each uncached action there, and reads
the outputs back by digest.

## Capabilities

| Capability | Support |
| --- | --- |
| Shared cache | Yes, over gRPC or Bazel's HTTP cache protocol |
| Remote execution | Yes, on gRPC services that implement the REAPI `Execution` service |
| Artifact publication | No |
| Project setup | Manual [configuration](#configuration) |
| Authentication | [Bearer, basic, OpenID Connect, or headers from environment variables](#authentication) |

Cross-machine cache reuse is verified against bazel-remote, NativeLink, and
Kura over gRPC, and against bazel-remote's HTTP port. Remote execution of
commands, annotated scripts, and build graph actions is verified against
NativeLink. Hosted services such as BuildBuddy and EngFlow are unverified.

## Prerequisites

- A gRPC endpoint for a REAPI v2 service that supports SHA-256 digests, or
  the URL of a Bazel HTTP cache.
- Permission for clients to write to the action cache. Struo publishes its
  results through `UpdateActionResult`, which some services allow only for
  specific instance names or credentials.
- For execution, workers whose platform provides the tools your actions run,
  and a POSIX `/bin/sh` for actions that set a working directory or redirect
  output.

## Configuration

Name the service in the repository root `struo.toml` and bind it to caching,
execution, or both:

```toml
[infrastructures.bazel]
kind = "reapi"
url = "grpcs://remote.example.com"
instance_name = "main"
platform = { OSFamily = "linux", container-image = "docker://ubuntu@sha256:..." }

[infrastructure.cache]
provider = "bazel"

[infrastructure.execution]
provider = "bazel"
```

| Field | Meaning |
| --- | --- |
| `url` | Service endpoint. `grpcs://` uses TLS with the system's root certificates; `grpc://` connects without TLS. `https://` and `http://` select [Bazel's HTTP cache protocol](#bazel-http-caches). |
| `instance_name` | REAPI instance name the service partitions entries by. Empty by default. gRPC only. |
| `auth` | Authentication table (`kind = "bearer"`, `"basic"`, or `"oidc"`). See [authentication](#authentication). |
| `headers_env` | Additional headers mapped to the environment variables holding their values, such as API-key or routing headers. |
| `read_only` | Read the shared cache without publishing to it. See [untrusted jobs](#restrict-untrusted-jobs). |
| `platform` | Platform properties each remote action requests. They are part of the action's cache key. |
| `execution_root` | Absolute directory the service runs each action in, for services that use a fixed one. |
| `max_concurrency` | Remote actions submitted at once. Defaults to 64. |

Remote execution reads inputs from the service's CAS, so bind
`infrastructure.cache` and `infrastructure.execution` to the same
infrastructure.

For a cache alone, the same fields also work as a direct `[cache_provider]`
table with `kind = "reapi"`, and as a personal default in
`~/.config/struo/config.toml`:

```toml
[cache_provider]
kind = "reapi"
url = "grpcs://remote.example.com"
```

### Authentication

Configure authentication under `[infrastructures.<name>.auth]` (or inline as
`auth = { ... }`). Credential fields name environment variables, never their
values, so tokens stay out of configuration files. A named variable that is
unset or empty means the machine has no credential: Struo never sends an
anonymous request, warns once, and uses only the local cache. Remote execution
fails with the same message.

For a bearer token:

```toml
[infrastructures.bazel]
kind = "reapi"
url = "grpcs://remote.example.com"

[infrastructures.bazel.auth]
kind = "bearer"
token_env = "REMOTE_TOKEN"
```

For a service that takes a user name and password, such as one behind a proxy
with basic authentication, name both variables. Struo sends them as one
`authorization: Basic` header over gRPC and HTTP alike, as Bazel does with
credentials in a `--remote_cache` URL:

```toml
[infrastructures.bazel]
kind = "reapi"
url = "grpcs://remote.example.com"

[infrastructures.bazel.auth]
kind = "basic"
username_env = "REMOTE_CACHE_USER"
password_env = "REMOTE_CACHE_PASSWORD"
```

For services that expect a custom header instead of `authorization`, or an
extra header alongside `auth`, use `headers_env`:

```toml
[infrastructures.bazel]
kind = "reapi"
url = "grpcs://remote.example.com"
headers_env = { "x-api-key" = "REMOTE_API_KEY" }
```

Leave `authorization` out of `headers_env` when `auth` is set. A `grpc://` URL
sends credentials without TLS, so use it only on a trusted network.

Environment-variable tokens in `bearer`, `basic`, and `headers_env` are read
when the command starts. A token that expires during a long command turns later
requests into refusals. Workload identity does not have this limit.

### Workload identity

Instead of a stored key, Struo can authenticate with the short-lived
[OpenID Connect](https://openid.net/developers/how-connect-works/) token that
the environment it runs in issues. Struo asks for a token whose audience is
the service, sends it as `authorization: Bearer <token>`, and asks for a new
one before it expires:

```toml
[infrastructures.bazel]
kind = "reapi"
url = "grpcs://remote.example.com"

[infrastructures.bazel.auth]
kind = "oidc"
```

Struo finds the token in this order:

- `STRUO_OIDC_TOKEN`, a JWT the job minted itself, such as a GitLab CI
  `id_tokens` entry whose `aud` claim matches the expected audience.
- GitHub Actions, when the workflow grants `permissions: id-token: write`.
- `amp orb id-token` inside an Amp orb.

Services that issue their own access tokens run an OAuth authorization server.
Configure the exchange in `~/.config/struo/config.toml` by naming its issuer,
and Struo trades the identity token there with the JWT bearer grant from RFC
7523 by default or the token exchange from RFC 8693:

```toml
# ~/.config/struo/config.toml
[infrastructures.bazel]
kind = "reapi"
url = "grpcs://remote.example.com"

[infrastructures.bazel.auth]
kind = "oidc"
authorization_server = "https://auth.example.com"
grant = "jwt-bearer"
scope = "cache"
```

The JWT bearer grant is the one Workload Authorization Grants use. Struo finds
the token endpoint in the issuer's RFC 8414 metadata (falling back to OpenID
Connect Discovery on a 404), checks that the metadata names the same issuer,
and requests the identity token for that issuer. Set `grant = "token-exchange"`
for an RFC 8693 server, and `resource` to name the API the access token is for.

| `auth` field (`kind = "oidc"`) | Meaning |
| --- | --- |
| `authorization_server` | Issuer identifier of the OAuth authorization server to trade the identity token at. Without it, the identity token itself is the bearer. User configuration only. |
| `grant` | `jwt-bearer` (default) or `token-exchange`. User configuration only. |
| `resource`, `scope` | Sent with the exchange. User configuration only. |
| `audience` | Audience of the identity token. Defaults to the authorization server, or the service's address. User configuration only. |

A workspace `struo.toml` can only set `auth = { kind = "oidc" }` with no
override fields, so the identity token is always scoped to the service's own
address. Setting `auth.audience` or token exchange (`auth.authorization_server`,
`grant`, `resource`, `scope`) in a workspace `struo.toml` fails to load: a
cloned repository could otherwise mint or exchange a token another service
trusts and receive it on a server it names. Define infrastructures that need a
custom audience or token exchange in `~/.config/struo/config.toml` and bind
them by name in `struo.toml`.

`kind = "oidc"` requires a `grpcs://` or `https://` URL (or loopback for local
testing) and cannot be combined with an `authorization` entry in `headers_env`.
Some services also need a fixed header to treat the token as workload
identity, such as EngFlow's `x-engflow-auth-method: oidc`; set it through
`headers_env`.

### Bazel HTTP caches

Bazel also speaks a plain HTTP cache protocol, and some servers, such as
bazel-remote's HTTP port, offer only that. Give the provider an `https://` URL
to use it, as you would with Bazel's `--remote_cache`:

```toml
[infrastructures.bazel]
kind = "reapi"
url = "https://bazel-cache.example.com"
headers_env = { "x-api-key" = "REMOTE_API_KEY" }
```

Struo stores its entries in the server's `ac/` and `cas/` paths, as described
in the [HTTP cache contract](/reference/infrastructure/cache#bazel-layout).
HTTP caches cannot run actions, so bind execution only to a `grpc://` or
`grpcs://` service. Credentials travel only over HTTPS, or plain HTTP to
`localhost`. To keep Struo's entries under a path, such as one per team,
include it in the URL.

### Restrict untrusted jobs

Struo cannot verify that a published result is correct, and the cache is
shared across branches. Give jobs that run untrusted code, such as pull
requests from forks, read-only credentials when the service supports them, and
set `read_only = true` or `STRUO_CACHE_READ_ONLY=1` so Struo reads the cache
without publishing to it. Remote execution still uploads the inputs it runs
with, so do not bind untrusted jobs to execution on a shared service.

## Usage

Run cacheable scripts and builds as usual for the shared cache. Add `--remote`
to run uncached actions on the service:

```sh
struo build --remote your_target
struo exec --remote -- uname -m
```

Annotated scripts select the service with `# struo remote "bazel"`. See
[Remote Execution](/guide/infrastructure/remote-execution) for declaring
inputs and outputs.

Verify sharing from a second machine with an empty local cache, the same
configuration and inputs. A hit on the first machine alone can come from its
local cache.

## Limits and cleanup

- Struo never deletes entries from the service; configure retention there.
  Struo reuses a result as soon as the service returns it, so the service
  should answer a miss when the result's content has been evicted, as
  bazel-remote and BuildBuddy do. Content evicted later is rebuilt when a
  build needs it.
- Struo keys content by BLAKE3 and stores it under SHA-256 digests. Each
  published blob also gets a small action-cache entry that maps one digest to
  the other, so Bazel and Struo do not share entries.
- Without `execution_root`, Struo resolves execution-root paths relative to the
  action's input root. Actions that use such paths together with a working
  directory are refused; set `execution_root` when the service runs actions in
  a fixed directory.
- The service may run an action more than once, so only duplicate-safe actions
  should run remotely.
- Struo does not support client certificates or custom certificate
  authorities yet.

## Next steps

- [Remote Execution](/guide/infrastructure/remote-execution): declare the
  inputs and outputs remote actions need.
- [Cache provider contract](/reference/infrastructure/cache#existing-reapi-transport):
  see the REAPI calls and digest mappings Struo uses.
