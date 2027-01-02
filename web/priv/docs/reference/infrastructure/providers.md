# Building a provider

If you run a cache, a fleet of machines or a place to publish files, Struo can use it. Teams choose a provider in their `struo.star`, and their targets and scripts stay the same whichever one they pick. Your service never has to understand those targets. Struo decides what to run and when a result can be reused, and asks you to store bytes or run a command.

You can supply any of these capabilities on its own. Most providers start with a remote cache:

- [Remote cache](/reference/infrastructure/cache) stores results and returns them unchanged. If you already speak one of the [protocols below](#integration-status), there is nothing to write. Otherwise you write an adapter.
- [Remote execution](/reference/infrastructure/execution) runs one command at a time, in isolation. With the Bazel Remote Execution API there is nothing to write. Otherwise you write an adapter.
- [Orchestrator](#supply-an-orchestrator) is a machine near the workers that runs Struo itself. You write an adapter.
- [Artifacts](/reference/infrastructure/artifacts) are finished builds that people download. You write an adapter and the service that stores them.
- [Live runs](/reference/events/) show people a run while it happens. You write an adapter and a service that receives the events. Struo sends them only to Tuist today.
- [Project setup](#set-up-projects-for-your-customers) connects a repository with `struo connect`. You write an integration with your sign-in.

## Integration status

Check first whether Struo already speaks your protocol. Three kinds need no work in Struo:

- `kind = "reapi"` works with a service that speaks the Bazel Remote Execution API (REAPI), for caching and, where the service supports it, execution. For caching, the service must let clients write action results and must [return their metadata unchanged](/reference/infrastructure/cache/reapi#find-content-by-struos-digest).
- `kind = "object_store"` works with any service that speaks the S3 or Azure Blob Storage API.
- `kind = "http_cache"` works with any HTTP server that supports `GET`, `HEAD` and `PUT` on a path. Some builds, such as native Cargo and Go projects, also store [dependency answers](/reference/infrastructure/cache#retained-answers), which need the server to create a record only when none exists.

If one of them fits, your customers can follow the [setup guide](/guide/infrastructure#available-providers) today, and you can go straight to [testing it](#test-the-cache-from-a-second-computer).

Anything else needs an **adapter**, the part of Struo that turns its requests into calls to your service. Adapters are compiled into Struo, so you add yours to the [Struo repository](https://github.com/tuist/struo). Keep your transport, sign-in and service behavior in the adapter, and use Struo's own caching and scheduling for the rest.

[Selecting tests by coverage](/guide/graph/test-selection#coverage-assisted-selection) and [handing tests out to CI jobs](/guide/graph/test-sharding#let-a-provider-hand-out-the-parts) work only with Tuist today, and have no contract for other providers yet.

The rest of this page builds a cache adapter and then adds the optional parts.

## Define the cache service

A cache service stores two kinds of things. The first is content: files, each named by a **digest**, which is a fingerprint of its bytes. The second is results. When Struo finishes a piece of work, it saves the exit code and the digests of the output and log files under an **action key**, which stands for the work and everything it read.

On another computer, Struo computes the same key and asks your service for it. If you have the result, Struo downloads the files it names and skips the work. Your service only stores bytes and gives them back. It doesn't open the files, compute keys or decide what can be reused. The contract describes [both kinds of record](/reference/infrastructure/cache#content-and-action-results).

## Agree on identity, access, and limits

These four answers shape the service, so settle them before you write the adapter:

- **Who can read and write what?** Check every request against the account it was signed in with. A project name in the request is only a claim, and must never grant access by itself.
- **How do people and CI jobs sign in?** Credentials must stay out of committed files, cache keys and logs.
- **How much do you store, and for how long?** Set quotas, a maximum file size and transfer limits on your side. When somebody cleans their local cache, nothing is deleted from yours.
- **What does a failure look like?** "I don't have it" and "I can't answer" need different responses. Struo does the work again after a miss, but an outage, a refused credential or damaged content is a problem to report. If you deleted a file that a result names, that result counts as missing.

## Implement the adapter and service together

Your adapter implements the [cache operations](/reference/infrastructure/cache#operations) that Struo calls. Register its `kind` where Struo reads `struo.star` and where it chooses a provider. People then declare your service with `infrastructure(...)` and select it with `use_infrastructure(cache = ...)`, like any other.

Order matters when you write. Upload the files before the result that names them, so nobody finds a result whose files aren't there yet. When you read, look in the local cache first, and check the bytes you download against their digest before you save them there. Stream large files within Struo's shared transfer budget instead of loading them into memory.

Pass failures on as what they are. Struo decides what to do when the cache is down, and it can't if your adapter reports an outage as a miss.

An adapter based on the Bazel Remote Execution API also has to keep its digest mappings and Struo's result metadata, as the [protocol page](/reference/infrastructure/cache/reapi#find-content-by-struos-digest) describes.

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

## Set up projects for your customers

Customers can start with an account and a project you created for them, a documented credential, and a few lines in `struo.star`. The cache needs nothing more.

If you want `struo connect` to do this for them, your integration has to find their session, list and create projects, and explain what to do when they lack permission or the name is taken. Only Tuist has this today, and its sign-in and setup code is its own, so you would write yours instead of copying its addresses. The [Tuist page](/guide/infrastructure/tuist#create-and-connect-a-project) shows what customers see.

## Test the cache from a second computer

A build that says `cached` doesn't prove that your service works, because the result can come from the local cache. Uploads don't prove it either: when one fails, the build goes on without it. So read the result from somewhere that has never seen it:

1. In a project you can throw away, build a target with your service configured.
2. Use a second computer, or a fresh checkout on the same one with `XDG_CACHE_HOME` set to an empty directory. Configure the same service, account and project.
3. Build the same target there. It should come from the cache, and its files should be identical to the first ones.

Then try what goes wrong in production: deleted content, a rejected credential, an outage, damaged files, an interrupted upload, and one customer asking for another's data. The [acceptance checks](/reference/infrastructure/cache#acceptance-checks) say what should happen in each case. Use throwaway data.

## Before customers use it

Customers need to know which versions of Struo support your service, what to write in `struo.star`, and how developers and CI jobs sign in. Publish your limits too: how much they can store and transfer, when you delete things, and which permission each action needs.

Keep the results of the tests above, and decide who answers when the service is down.

## Read next

- [Remote cache contract](/reference/infrastructure/cache), for what every cache
  must do, its protocols and the acceptance checks.
- [Remote execution contract](/reference/infrastructure/execution), if your
  service also runs actions.
- [Infrastructure providers](/guide/infrastructure/#available-providers), to see
  how existing provider pages document setup for customers.
