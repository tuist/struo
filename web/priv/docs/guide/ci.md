# Share a Build Cache Between Local Development and CI

When a continuous integration (CI) job starts on a fresh machine, it can download results from your laptop or an earlier job. A shared build cache works in both directions, so you can also reuse what CI built.

The inputs and platform must match. [Check for a cache hit](#check-that-sharing-works) on a second machine before giving more jobs permission to publish results.

::: cards
- checkup_list [Prepare CI cache sharing](/reference/infrastructure/cache): Draft a workflow and check which jobs can save results without starting a CI run.

  Read https://struo.run/docs-markdown/guide/ci for the exact steps. Inspect this project's existing CI workflow and draft local, reversible changes to run its Struo build and tests with shared caching. Use placeholder endpoints and credential variable names only. Use no real secrets, remote writes, provisioning, pushes, CI dispatches, or settings changes. Verify the workflow uses the intended pinned Struo version, installs required project tools, and gives untrusted jobs read-only cache policy without exposing credentials to forks. Run local syntax checks where available, but do not execute project code until you have checked for publishing or other side effects. Report the diff and the two-machine cache-hit check that remains for an authorized operator.
:::

<!-- reference -->

## Run Struo in a workflow

Pin the same Struo release in your team's tool setup for CI and developers. Add your CI service's checkout and tool-installation steps, then run:

```sh
struo --version
struo build
struo test
```

Choose your CI service's push and pull-request events, and replace the build and test commands with your own when needed. An npm project that builds and
tests with [scripts](/guide/scripted/) installs its packages first:

```sh
npm ci
./scripts/build.sh
./scripts/test.sh
```

Your project's compiler or runtime must be installed too, for example with your CI
service's own setup step. Tools that you
[declare in `struo.star`](/guide/graph/system-dependencies) need no step here, because
Struo downloads them.

This works, but every job starts with an empty cache and does all the work.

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

Commit the file. From now on, a computer that doesn't have a result checks the
shared cache before doing the work, and uploads what it finishes.

## Give CI access

Pass credentials from the CI service's secret store to the job as environment variables. For this server, map the stored token to `BUILD_CACHE_TOKEN`. Set this variable for untrusted jobs:

```sh
export STRUO_CACHE_READ_ONLY=1
```

Anyone who can write to a shared cache decides what others restore from it. The
setting therefore lets pull requests read results without publishing any. Select it from the CI service's authenticated event metadata. For
stronger protection, also give pull requests a key that can only read.

Pull requests from forks get no secrets. Struo warns that it has no credential
for the shared cache and uses only the local one, so those jobs still build and
test, just without shared results.

## Check that sharing works

Run a build on one computer, then on a second one that has never built the same
commit. The second one should report cache hits.

If a script misses instead, compare what differs between the two computers, such as
the version of a tool that a `fingerprint` line prints.
[Share results between computers](/guide/scripted/caching#share-results-between-computers)
explains what Struo compares.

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
