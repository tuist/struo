# Object Storage Cache

Share build results through storage you own without running a cache server. Try a local directory first: save a result from one cache and check that a second, empty cache can retrieve it from the directory.

Before you rely on a cloud storage bucket, repeat the check there. We've tested shared directories and simulated storage services, not live cloud services.

::: cards
- checkup_list [Try a shared directory](/guide/infrastructure/object-storage#usage): Verify reuse without a cloud account.

  Read https://struo.run/docs-markdown/guide/infrastructure/object-storage for the exact steps. Help me try an object-storage cache using only a disposable local file:// directory. Inspect a small build for side effects before running it, isolate its configuration and local cache from my normal setup, and keep changes local and reversible. Use no real secrets, remote writes, or provisioning, and do not alter shared storage. Verify a second isolated local cache restores the same result from the directory-backed cache. Show the cache-hit evidence and explain why a repeat in the original local cache alone would not prove sharing. Report any check you could not run.
:::

<!-- reference -->

Every computer keeps its [local cache](/guide/concepts#cache). When a result isn't there, Struo checks the bucket before doing the work, and uploads what it finishes.

## Capabilities

| Capability | Support |
| --- | --- |
| Shared cache | Yes |
| Remote execution | No; choose a [provider that runs actions](/guide/infrastructure/#available-providers) |
| Artifact publication | No |
| Project setup | Manual [configuration](#configuration) |
| Authentication | Each cloud's [usual credentials](#authentication) |

## Prerequisites

- A bucket or container in Amazon S3, Azure Blob Storage, or a service compatible
  with S3. A local or mounted directory also works.
- Credentials that can read and write, and read-only ones for jobs that run
  untrusted code.

Struo is tested against S3 and Azure emulators and a shared directory, not the
live cloud services. [Check that sharing works](#usage) with your bucket before
you rely on it.

## Configuration

Describe the bucket in the `struo.star` at the root of your repository, then
select it as the cache:

```starlark
infrastructure(
    name = "team_cache",
    kind = "object_store",
    url = "s3://acme-build-cache/struo",
)

use_infrastructure(cache = {"provider": "team_cache"})
```

`team_cache` is a name you choose. The start of the URL selects the service, and
the path after the bucket is the folder Struo writes to:

| URL | Service |
| --- | --- |
| `s3://bucket/prefix` | Amazon S3 and compatible services |
| `az://container/prefix` | Azure Blob Storage |
| `file:///absolute/directory` | A local or mounted directory |

To try shared caching without a cloud account, use a `file://` directory. If it is
on a network drive that several computers write to, the drive must be able to
rename a file in one step, or a computer can read a half-written result.

For Azure, you can name the account in the URL, as in
`abfss://container@account.dfs.core.windows.net/prefix`. Struo rejects URLs that
contain a password, a query, or a fragment.

To use the same bucket for all your projects,
[describe it for yourself](/guide/infrastructure/#use-one-provider-for-all-your-projects)
instead.

### Set the region or endpoint

`options` passes settings to the storage service. This example uses Cloudflare R2:

```starlark
infrastructure(
    name = "team_cache",
    kind = "object_store",
    url = "s3://acme-build-cache/struo",
    options = {
        "endpoint": "https://ACCOUNT_ID.r2.cloudflarestorage.com",
        "region": "auto",
    },
)
```

Some services compatible with S3 also need
`virtual_hosted_style_request = "true"`. A server without TLS, such as a local
MinIO, needs `allow_http = "true"`.

Option names are the
[configuration keys of the `object_store` library](https://docs.rs/object_store/latest/object_store/),
with or without `aws_` or `azure_` in front, plus `profile` for S3. Struo rejects
unknown names. It also rejects options that hold a credential, such as
`secret_access_key` or `account_key`; set those in the environment instead.

### Authentication

Struo reads the same environment variables and sign-ins as each cloud's own tools.

**Amazon S3 and compatible services** use the same credentials as the AWS CLI, in
this order:

1. `AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`, and `AWS_SESSION_TOKEN`.
2. The profile named by `AWS_PROFILE`, or `default`, in `~/.aws/config` and
   `~/.aws/credentials`. This includes single sign-on (SSO),
   `credential_process`, and assumed roles.
3. `AWS_WEB_IDENTITY_TOKEN_FILE` with `AWS_ROLE_ARN`, which GitHub Actions and
   other CI services can provide instead of a stored key.
4. The credentials that ECS, EKS, and EC2 give to the machine.

Struo renews temporary credentials before they expire. For an SSO profile, run
`aws sso login --profile <name>` first, because Struo doesn't open a browser.
When the session expires, Struo runs actions locally and prints a warning.

To always use one profile, name it in `options`:

```starlark
infrastructure(
    name = "team_cache",
    kind = "object_store",
    url = "s3://acme-build-cache/struo",
    options = {"profile": "build-cache"},
)
```

Without a `region` option or `AWS_REGION`, Struo uses the profile's region. If you
set `skip_signature`, `role_arn`, `web_identity_token_file`, or a container or
metadata endpoint in `options`, Struo doesn't read `~/.aws` profiles, and you
can't combine that option with `profile`.

**Azure Blob Storage** uses one of these:

- `AZURE_STORAGE_ACCOUNT_NAME` with `AZURE_STORAGE_ACCOUNT_KEY`.
- A SAS token in `AZURE_STORAGE_SAS_TOKEN`.
- A service principal in `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, and
  `AZURE_TENANT_ID`.
- Workload identity through `AZURE_FEDERATED_TOKEN_FILE`, or managed identity.
- The Azure CLI, when `options` sets `use_azure_cli = "true"`.

## Usage

Run your scripts and builds as usual. To check that sharing works, run the same
work on a second computer that has never built it. It should report a cache hit.
A hit on the first computer can come from its own local cache.

To check on one computer, make two fresh copies of the same project without
`.struo/` or previous outputs. Point both at the same empty `file://` directory
outside the copies. Give each a separate home directory and separate
`XDG_CACHE_HOME` and `XDG_CONFIG_HOME` directories so they can't share a local cache.
Build in the first copy, then run `STRUO_CACHE_READ_ONLY=1 struo build` in the
second. Check for a cache hit and compare the output files from both builds.

[Use Struo in CI](/guide/ci) covers workflow commands and cache access policy. For a bucket, use the authentication settings above.

Restoring a result takes several requests, at least one for each file. If your
service charges per request, include that in the cost.

### Restrict untrusted jobs

Anyone who can write to the bucket decides what others restore from it. Give jobs
that run untrusted code, such as pull requests from forks, read-only credentials.
Also set `STRUO_CACHE_READ_ONLY=1` for them, so Struo doesn't publish.

To make a whole project read-only, set it in `struo.star`:

```starlark
infrastructure(
    name = "team_cache",
    kind = "object_store",
    url = "s3://acme-build-cache/struo",
    read_only = True,
)
```

The environment variable can't turn publishing back on for that project.

To keep teams or trust levels apart, use a separate bucket or folder with its own
credentials for each.

### Failures

- **Unreachable or throttled service:** each request retries up to three times
  within 30 seconds. After that, the action runs locally and the result is kept
  in the local cache.
- **No credentials anywhere in the AWS chain, with no profile named:** Struo
  warns once and uses only the local cache, so a machine nobody has signed in
  on still builds.
- **Rejected or misconfigured credentials, a named profile that does not
  exist, or denied access:** the command
  fails rather than silently running without the shared cache. Fix the
  credentials, or set `STRUO_CACHE_PROVIDER=local` to bypass the bucket for one
  invocation. An explicit STS authentication or role-permission refusal
  also fails the command rather than falling back to local execution, as do
  rejected Azure OAuth token exchanges.
- **Unreachable credential source:** when the source exists but cannot answer,
  such as the SSO portal or STS while offline, or when an SSO session has
  expired, the action runs locally. The warning gives safe recovery guidance;
  credential helper output, including Azure CLI stderr, and raw provider
  diagnostic details are not logged because they can contain secrets.
- **Corrupt or truncated content:** it is rejected before it enters the local
  cache, and the command reports the corruption.

Publishing is best effort. A failed upload is logged as a warning, and the
command still succeeds with its local result.

## Cleanup

Struo never deletes anything from the bucket, and cleaning your local cache
doesn't affect it. Add a lifecycle rule in the storage service, for example one
that deletes objects under the prefix after 30 days and aborts incomplete
multipart uploads after one day.

Deleting old results is safe: Struo runs the action again when a result is gone.

## Next steps

- [Use Struo in CI](/guide/ci): pass the credentials to your jobs.
- [HTTP Build Cache](/guide/infrastructure/http-cache): share results through a
  server instead of a bucket.
- [Cache provider contract](/reference/infrastructure/cache): see how Struo lays
  out the bucket.
