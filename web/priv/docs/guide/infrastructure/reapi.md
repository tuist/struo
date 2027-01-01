# Bazel Remote Execution API

You can use a Bazel remote cache without moving your project to Bazel. If your service supports the Bazel Remote Execution API (REAPI), Struo can store and retrieve its own build results there.

Caching reuses finished work. [Remote execution](/guide/infrastructure/remote-execution) sends new work to other machines and needs a service with workers. An HTTP-only cache can't run build steps.

::: cards
- checkup_list [Review a REAPI connection](/reference/infrastructure/cache#existing-reapi-transport): Check your settings without contacting the service.

  Read https://struo.run/docs-markdown/guide/infrastructure/reapi for the exact steps. Review or draft local REAPI configuration with placeholder endpoints and credential variable names. Keep changes local and reversible; use no real secrets, remote writes, provisioning, authentication exchanges, or remote execution. Verify transport and TLS requirements, ensure cache and execution select the same server, and check worker platform settings and read-only policy. Confirm custom workload audiences and token exchanges stay in user configuration rather than the repository. Report exact local findings and the small cache-sharing and execution checks an authorized operator must run later.
:::

<!-- reference -->

Struo doesn't support client certificates or a custom certificate authority.

These servers share the [Remote Execution API](https://github.com/bazelbuild/remote-apis), or REAPI, which is why the settings below say `reapi`. If you don't have such a server, pick from the [available providers](/guide/infrastructure/#available-providers) instead.

## Capabilities

| Capability | Support |
| --- | --- |
| Shared cache | Yes |
| Remote execution | Yes, on servers that can run actions |
| Artifact publication | No |
| Project setup | Manual [configuration](#configuration) |
| Authentication | [Bearer, basic, OpenID Connect, or headers from environment variables](#authentication) |

| Server directory | Struo verification |
| --- | --- |
| bazel-remote | Shared cache |
| NativeLink | Shared cache and remote execution |
| Kura | Shared cache |
| BuildBuddy, EngFlow, Buildbarn, Buildfarm | Compatible protocol candidates; verify on a small project before relying on them |

## Prerequisites

- The server's address. It must support version 2 of the protocol with SHA-256,
  as current servers do, or be a [Bazel HTTP cache](#bazel-http-caches).
- Permission to write to its action cache, the part of the server that records
  finished actions. Some services allow this only for certain credentials or
  instance names.
- A TLS certificate that your computers already trust. Struo does not support
  client certificates or a custom certificate authority.
- For remote execution, workers that have the tools your actions use, and
  `/bin/sh`.

## Configuration

To share results, describe the server in the `struo.star` at the root of your
repository and select it as the cache:

```starlark
infrastructure(
    name = "bazel",
    kind = "reapi",
    url = "grpcs://remote.example.com",
)

use_infrastructure(cache = {"provider": "bazel"})
```

`bazel` is a name you choose. To also run actions on the server, select it for
execution and describe the workers you want:

```starlark
infrastructure(
    name = "bazel",
    kind = "reapi",
    url = "grpcs://remote.example.com",
    instance_name = "main",
    platform = {"OSFamily": "linux", "container-image": "docker://ubuntu@sha256:..."},
)

use_infrastructure(
    cache = {"provider": "bazel"},
    execution = {"provider": "bazel"},
)
```

Workers read their input files from the cache, so use the same server for both.
If an input name contains `?`, set `OSFamily` in `platform` to match your
worker (`Linux`, `Darwin`, or `macOS`, case insensitive). Struo refuses to
send these inputs when the worker OS is unknown or unsupported.

| Field | Meaning |
| --- | --- |
| `url` | Server address. `grpcs://` uses TLS and `grpc://` does not. `https://` and `http://` are for [Bazel HTTP caches](#bazel-http-caches). |
| `instance_name` | Name of the area on the server to use, if your service gave you one. Not used with HTTP caches. |
| `auth` | How to sign in. See [authentication](#authentication). |
| `headers_env` | Extra headers to send, each with the environment variable that holds its value. |
| `read_only` | Set to `True` to read shared results without publishing any. See [untrusted jobs](#restrict-untrusted-jobs). |
| `platform` | The worker properties each action asks for, as your service documents them. Changing them runs actions again. |
| `execution_root` | Absolute directory the server runs actions in, for services that use a fixed one. |
| `max_concurrency` | How many actions to send at once. Defaults to 64. |

Set `execution_root` if Struo refuses an action because it needs an absolute path
together with a working directory.

To use the same server for all your projects,
[describe it for yourself](/guide/infrastructure/#use-one-provider-for-all-your-projects)
instead.

Most services accept a bearer token, a user name and password, or an API key
header, which [Authentication](#authentication) covers. You need
[Workload identity](#workload-identity) only when CI should sign in without a
stored key.

### Authentication

Configure authentication with the `auth` argument. Credential fields name environment variables, never their
values, so tokens stay out of configuration files. A named variable that is
unset or empty means the machine has no credential: Struo never sends an
anonymous request, warns once, and uses only the local cache. Remote execution
fails with the same message.

For a bearer token:

```starlark
infrastructure(
    name = "bazel",
    kind = "reapi",
    url = "grpcs://remote.example.com",
    auth = {"kind": "bearer", "token_env": "REMOTE_TOKEN"},
)
```

For a service that takes a user name and password, such as one behind a proxy
with basic authentication, name both variables. Struo sends them as one
`authorization: Basic` header over gRPC and HTTP alike, as Bazel does with
credentials in a `--remote_cache` URL:

```starlark
infrastructure(
    name = "bazel",
    kind = "reapi",
    url = "grpcs://remote.example.com",
    auth = {
        "kind": "basic",
        "username_env": "REMOTE_CACHE_USER",
        "password_env": "REMOTE_CACHE_PASSWORD",
    },
)
```

For services that expect a custom header instead of `authorization`, or an
extra header alongside `auth`, use `headers_env`:

```starlark
infrastructure(
    name = "bazel",
    kind = "reapi",
    url = "grpcs://remote.example.com",
    headers_env = {"x-api-key": "REMOTE_API_KEY"},
)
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

```starlark
infrastructure(
    name = "bazel",
    kind = "reapi",
    url = "grpcs://remote.example.com",
    auth = {"kind": "oidc"},
)
```

Struo finds the token in this order:

| Token source, in order | Requirement |
| --- | --- |
| `STRUO_OIDC_TOKEN` | A JWT the job minted itself, such as a GitLab CI `id_tokens` entry whose `aud` claim matches the expected audience |
| GitHub Actions | Workflow grants `permissions: id-token: write` |
| Amp orb | `amp orb id-token` is available |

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

A `struo.star` can only set `auth = {"kind": "oidc"}` with no
override fields, so the identity token is always scoped to the service's own
address. Setting `auth.audience` or token exchange (`auth.authorization_server`,
`grant`, `resource`, `scope`) in a `struo.star` fails to load: a
cloned repository could otherwise mint or exchange a token another service
trusts and receive it on a server it names. Define infrastructures that need a
custom audience or token exchange in `~/.config/struo/config.toml` and bind
them by name in `struo.star`.

`kind = "oidc"` requires a `grpcs://` or `https://` URL (or loopback for local
testing) and cannot be combined with an `authorization` entry in `headers_env`.
Some services also need a fixed header to treat the token as workload identity; set it through `headers_env`:

| Service | Required header |
| --- | --- |
| EngFlow | `x-engflow-auth-method: oidc` |

### Bazel HTTP caches

Some Bazel cache servers expose an HTTP interface instead of gRPC. Give
an `https://` URL to use one:

```starlark
infrastructure(
    name = "bazel",
    kind = "reapi",
    url = "https://bazel-cache.example.com",
    headers_env = {"x-api-key": "REMOTE_API_KEY"},
)

use_infrastructure(cache = {"provider": "bazel"})
```

An HTTP cache can't run actions. Struo sends credentials only over HTTPS, or over
plain HTTP to `localhost`. To keep results in their own folder, such as one per
team, add the folder to the URL.

### Restrict untrusted jobs

Anyone who can write to the cache decides what others restore from it, and all
branches share it. Give jobs that run untrusted code, such as pull requests from
forks, read-only credentials when the service supports them. Also set
`read_only = True` in `struo.star` or `STRUO_CACHE_READ_ONLY=1` in the environment, so Struo doesn't publish.

Remote execution still uploads the files an action reads, even with these
settings. Don't let untrusted jobs run actions on a shared server.

## Usage

Run your scripts and builds as usual to use the shared cache. To check that
sharing works, run the same work on a second computer that has never built it. It
should report a cache hit. A hit on the first computer can come from its own local
cache.

Add `--remote` to run the actions that aren't cached on the server:

```sh
struo build --remote your_target
struo exec --remote -- uname -m
```

The server can run an action more than once, so use `--remote` only for actions
that are safe to repeat. [Remote Execution](/guide/infrastructure/remote-execution)
shows how to select the server in a script and declare its inputs and outputs.

Bazel and Struo can use the same server side by side, but they don't reuse each
other's results.

## Cleanup

Struo never deletes anything from the server, so set up retention there. Choose a
service that reports a miss once it has deleted part of a result. If content disappears later, Struo runs the action again when a
build needs it.

| Service | Reports a miss for a partially deleted result |
| --- | --- |
| bazel-remote | Yes |
| BuildBuddy | Yes |

A build publishes results while later actions run and waits for the rest before
it exits. If you kill a build, its last results may not reach the server, and
another computer then runs those actions again.

## Next steps

- [Remote Execution](/guide/infrastructure/remote-execution): prepare actions to
  run on another computer.
- [Use Struo in CI](/guide/ci): pass the credentials to your jobs.
- [Cache provider contract](/reference/infrastructure/cache#existing-reapi-transport):
  see the requests Struo makes, if you operate the server.
