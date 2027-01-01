# Building a Provider

If you run a cache, a fleet of machines or a place to publish files, Struo can use it. Teams choose a provider in their `struo.star`, and their targets and scripts stay the same whichever one they pick. Your service never has to understand those targets. Struo decides what to run and when a result can be reused, and asks you to store bytes or run a command.

You can supply any of these on its own:

| What you supply | Needed? | Work for you |
| --- | --- | --- |
| [A cache](/reference/infrastructure/cache) that stores results and returns them unchanged | Start here | None with a protocol below, else an adapter |
| [Execution](/reference/infrastructure/execution) of one command at a time, in isolation | Optional | None with the Bazel Remote Execution API, else an adapter |
| [Artifacts](/reference/infrastructure/artifacts), finished builds that people download | Optional | An adapter and the service |
| [Live run events](/reference/events/), the progress of a run | Optional | An adapter and a service that receives them. Struo sends them only to Tuist today |
| [An orchestrator](#supply-an-orchestrator), a machine near the workers that runs Struo | Optional | An adapter |
| [Project setup](#make-onboarding-optional-and-explicit) with `struo connect` | Optional | An integration with your sign-in |

## Integration status

Check first whether Struo already speaks your protocol. Three kinds need no work in Struo:

- `kind = "reapi"` works with a service that speaks the Bazel Remote Execution API (REAPI), for caching and, where the service supports it, execution. For caching, the service must let clients write action results and must [return their metadata unchanged](/reference/infrastructure/cache#existing-reapi-transport).
- `kind = "object_store"` works with any service that speaks the S3 or Azure Blob Storage API.
- `kind = "http_cache"` works with any HTTP server that supports `GET`, `HEAD` and `PUT` on a path. Some builds, such as native Cargo and Go projects, also store [dependency answers](/reference/infrastructure/cache#retained-answers), which need the server to create a record only when none exists.

If one of them fits, your customers can follow the [setup guide](/guide/infrastructure#available-providers) today, and you can go straight to [testing it](#validate-a-cache-without-a-local-false-positive).

Anything else needs an **adapter**, the part of Struo that turns its requests into calls to your service. Adapters are compiled into Struo, so you add yours to the [Struo repository](https://github.com/tuist/struo). Keep your transport, sign-in and service behavior in the adapter, and use Struo's own caching and scheduling for the rest.

The rest of this page builds a cache adapter and then adds the optional parts.

## Define the cache service

Your service provides two things:

- **Content storage:** read, write, and check the availability of immutable
  blobs, which are files addressed by a **digest**, a fingerprint of their contents.
- **Action results:** look up and publish the result of a piece of work, with its
  exit code and references to output and log blobs. An **action key** identifies the
  work and everything it read.

Struo computes action keys, maintains the local cache, and captures and restores
outputs. The service treats action keys and stored output data as opaque: it
stores and returns bytes rather than interpreting artifacts or deciding when a
build can reuse them. See [content and action results](/reference/infrastructure/cache#content-and-action-results).

## Agree on identity, access, and limits

Before implementing the integration, decide:

1. **Tenant scope.** Which authenticated account/project can read cached
   content and publish results? Authorize every request; a caller-supplied
   account or project name must never grant access by itself.
2. **Credentials.** How do developers and CI authenticate? Keep provider
   credentials out of committed configuration, cache keys, and logs.
3. **Capacity and retention.** Define storage quotas, maximum object sizes,
   request and transfer limits, and eviction policies. Enforce them on your
   service; local cache cleanup does not delete remote data.
4. **Failure behavior.** Distinguish a confirmed cache miss from an outage,
   refused credentials, malformed responses, or corrupt content. An entry
   whose referenced content has been evicted is a miss, not a partial hit.

## Implement the adapter and service together

Implement the [provider-neutral cache operations](/reference/infrastructure/cache#provider-neutral-operations)
and register your provider kind with Struo's manifest parsing and provider
resolution.

Preserve these behaviors in the adapter:

- Keep the local cache and consult it before fetching remote content.
- Publish referenced blobs before publishing the action result.
- Verify downloaded bytes before making them available locally; use bounded
  streaming and the shared transfer budget for large objects.
- Preserve the distinction between missing data and failures so Struo can
  apply its cache policy.

If you use the Bazel Remote Execution API (REAPI), preserve its digest mappings and Struo result
metadata, along with authentication, endpoint discovery, and tenant scoping. See the
[wire contract](/reference/infrastructure/cache#existing-reapi-transport).
Other transports must preserve the same provider-neutral behavior.

Document how users configure a named provider with `infrastructure(...)`
and select it with `use_infrastructure(cache = ...)`. Use the existing manifest
structure rather than introducing another configuration file.

## Supply an orchestrator

A provider can also supply the
[orchestrator](/guide/infrastructure/remote-execution#run-struo-next-to-the-workers),
the machine that remote builds and tests are run from. Struo decides which files to
send, keeps the copy up to date, and remembers the machine. The adapter only has to:

- **Create and find a machine.** Creating returns an identifier that reaches the
  same machine in a later run. Give machines a lifetime, so a forgotten one ends.
- **Start a command** from an argument list, without a shell. A request resent
  after a lost response must not start the command twice. Don't store the
  command's environment variables.
- **Stream output** in order, keeping stdout and stderr apart. After a dropped
  connection, continue without losing or repeating bytes. Report the exit code.
- **Cancel a command** as an interrupt would, so it can clean up.
- **Copy a file** to and from an absolute path.
- **Say whether a machine is gone.** Struo replaces a machine only when the
  provider confirms this. A paused or unreachable machine is not gone.
- **Delete a machine.** Deleting one that is gone succeeds.

Machines run `linux/x86_64` and need `sh`, `tar`, and `zstd`. Give each command its
own short-lived credentials for the cache and the workers, limited to what the
person who started it may do. Struo sends no credentials of its own.

## Make onboarding optional and explicit

Start with a manually provisioned account and project, documented credentials,
and a working cache binding. Automated project creation is not required for
the cache to work.

If you also support `struo connect`, implement session detection, project
listing and creation, and useful permission and conflict errors. The current
provisioner and login dispatch support Tuist only; another provider needs its
own integration, not a copy of Tuist's HTTP routes. See how the
[Tuist page](/guide/infrastructure/tuist#create-and-connect-a-project)
documents it.

## Validate a cache without a local false positive

Check that another client can reuse a result stored on your service:

1. In a disposable project, publish an action result and its referenced blobs.
2. Use a second client with an empty local cache (on the same computer, set
   `XDG_CACHE_HOME` to an empty directory and use a fresh checkout), configured for the same
   service, account, and project, to retrieve that result and its blobs.
3. Confirm that the result matches and the restored bytes are identical.

The empty local cache matters: otherwise a successful read could come entirely
from the first client's local storage. A successful write alone is not proof
of remote publication, because the current adapter treats remote writes as
best-effort.

Before shipping, also verify eviction, denied access, outages, corrupt content,
interrupted transfers, and isolation between tenants. The
[cache acceptance checks](/reference/infrastructure/cache#acceptance-checks)
describe the expected outcomes. Use disposable data for these tests.

## Handoff checklist

Before customers use the integration, publish:

- The supported Struo revision, provider kind, `struo.star` example, and
  developer/CI authentication instructions.
- Storage and transfer limits, retention and eviction policies, and the
  permissions needed to read and publish entries.
- Evidence of reuse from an empty local cache, byte-for-byte restoration,
  tenant isolation, and the failure checks above.
- Operational ownership and incident procedures for the cache service.

## Read next

- [Cache Provider Contract](/reference/infrastructure/cache), for the exact
  operations, wire format, and acceptance checks.
- [Execution Provider Contract](/reference/infrastructure/execution), if your
  service also runs actions.
- [Infrastructure providers](/guide/infrastructure/#available-providers), to see
  how existing provider pages document setup for customers.
