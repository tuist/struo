# CI Build Cache

A shared build cache lets a continuous integration (CI) job reuse work from earlier builds, even on a fresh machine. Your laptop can also reuse results that CI saved.

For example, if you change only the app, CI can download its unchanged libraries and build the app on the CI machine. To move that work to another machine too, use [remote execution](/guide/infrastructure/remote-execution).

::: cards prompt
- checkup_list [Cache provider reference](/reference/infrastructure/cache): Check which jobs can share results.

  Help CI reuse builds from earlier jobs. Inspect this project's workflow and Struo settings. Draft a local diff that keeps the existing build and test checks. Reuse the pinned installer and tool setup. If you can't verify them, ask me instead of guessing.

  Only trusted jobs may publish results. Use placeholders for the endpoint and secret names. Keep write credentials out of pull requests and all secrets out of fork jobs. Check the workflow syntax locally and explain how I'd verify reuse on a fresh runner. Don't run project code, access secrets, contact a cache, change CI settings, push or start a job.

  Read https://struo.run/docs-markdown/guide/ci for the setup and permissions.
:::

<!-- reference -->

## Run Struo in a workflow

Pin the same Struo release in your team's tool setup for CI and developers. Add your CI service's checkout and tool-installation steps, then run:

```sh
struo --version
struo build
struo test
```

Keep the commands that already check your project, including any [scripts](/guide/scripted/). The runner needs the same tools as your development machine. Use your existing setup steps for tools the project doesn't [declare in Struo](/guide/graph/system-dependencies).

## Share a cache

Name a place for shared results in the `struo.star` at the root of your
repository. This example uses an HTTP cache server:

```starlark
infrastructure(
    name = "team_cache",
    kind = "http_cache",
    url = "https://cache.example.com",
    auth = {"kind": "bearer", "token_env": "BUILD_CACHE_TOKEN"},
)

use_infrastructure(cache = {"provider": "team_cache"})
```

The first call describes the server and gives it a name you choose. The second
one selects it. You can also use a [storage bucket](/guide/infrastructure/object-storage) or a hosted service. See
[the providers](/guide/infrastructure/#available-providers) and what each needs
to sign in.

When a result isn't in the [local cache](/guide/local-execution/local-cache), Struo checks the shared cache before running the step. Jobs with write access can save new results for other machines.

## Give CI access

Anyone who can write to the cache can influence what other builds restore. Give the write token only to trusted jobs, such as builds of your protected main branch. For this example, pass it from the CI secret store as `BUILD_CACHE_TOKEN`.

For pull requests, use a separate token that the server restricts to reads, and tell Struo to skip uploads:

```sh
export STRUO_CACHE_READ_ONLY=1
```

The variable controls Struo, but code in the job can unset it. If the server only issues write tokens, keep them out of pull requests. Decide which jobs get credentials using the CI service's event and branch information.

Give fork jobs no secrets. With the HTTP setup above, Struo warns when `BUILD_CACHE_TOKEN` is missing and uses only the local cache.

## Check that sharing works

Build a cacheable target in a trusted job. Run the same command at the same commit on a fresh runner with an empty local cache, the same platform and tools, and read access to the same server. Look for `cached` on the second run and check that the output matches. Repeating the build on the first runner can give you a local hit even if sharing doesn't work.

If the second runner builds the target again, check for authentication warnings and [compare the inputs](/guide/memory/evidence). For a script, check the [tool versions it records](/guide/scripted/caching#share-results-between-computers).

## Run only the affected tests

On a large project, you can skip tests a change can't affect. Pass the changed
files to `struo test`:

```sh
struo test --changed-path src/library.rs
```

See [Test Selection](/guide/graph/test-selection) for more, and
[Test Sharding](/guide/graph/test-sharding) to divide the rest.

## Next steps

- [Infrastructure](/guide/infrastructure/): compare the places to keep a shared
  cache.
- [Test Sharding](/guide/graph/test-sharding): run one set of tests
  in several jobs.
- [Remote Execution](/guide/infrastructure/remote-execution): move slow work off
  the CI machine.
