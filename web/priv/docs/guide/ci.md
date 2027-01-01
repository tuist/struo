# Use Struo in CI

Run the same Struo commands in CI as on your laptop, then share one cache so CI
only does work that nobody has done before.

## Run Struo in a workflow

Pin Struo in the repository, so CI and every developer use the same version:

```sh
mise use "github:tuist/struo@$(mise latest github:tuist/struo)"
```

That writes the version to `mise.toml`. Commit the file. A CI job then installs
what `mise.toml` lists and calls Struo. This is a complete GitHub Actions
workflow; other CI services need the same three commands:

```yaml
name: CI

on:
  push:
    branches: [main]
  pull_request:

jobs:
  test:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v6
      - name: Install tools
        run: |
          curl -fsSL https://mise.run | sh
          ~/.local/bin/mise trust
          ~/.local/bin/mise install
      - name: Build and test
        run: |
          ~/.local/bin/mise exec -- struo build
          ~/.local/bin/mise exec -- struo test
```

Replace the last step with your own commands. An npm project that builds and
tests with [scripts](/guide/scripted/) installs its packages first:

```yaml
      - name: Build and test
        run: |
          ~/.local/bin/mise exec -- npm ci
          ~/.local/bin/mise exec -- ./scripts/build.sh
          ~/.local/bin/mise exec -- ./scripts/test.sh
```

Your project's compiler or runtime must be installed too, for example with your CI
service's own setup step. Tools that you
[declare in `struo.star`](/guide/graph/system-dependencies) need no step here, because
Struo downloads them.

This works, but every job starts with an empty cache and does all the work.

## Share a cache

Name a place for shared results in the `struo.star` at the root of your
repository. This example uses a storage bucket:

```starlark
infrastructure(
    name = "team_cache",
    kind = "object_store",
    url = "s3://acme-build-cache/struo",
)

use_infrastructure(cache = {"provider": "team_cache"})
```

The first call describes the bucket and gives it a name you choose. The second
one selects it. You can also use a cache server or a hosted service. See
[the providers](/guide/infrastructure/#available-providers) and what each needs
to sign in.

Commit the file. From now on, a computer that doesn't have a result checks the
shared cache before doing the work, and uploads what it finishes.

A restored result holds only the outputs a target declares. A target that
installs a tool on the computer leaves nothing on the next one, so
[make the tool an output](/reference/prelude/genrule#install-a-tool) or install
it in a workflow step before Struo runs.

## Give CI access

Pass the credentials to the job as environment variables. For this bucket:

```yaml
jobs:
  test:
    runs-on: ubuntu-latest
    env:
      AWS_ACCESS_KEY_ID: ${{ secrets.STRUO_CACHE_ACCESS_KEY_ID }}
      AWS_SECRET_ACCESS_KEY: ${{ secrets.STRUO_CACHE_SECRET_ACCESS_KEY }}
      AWS_REGION: us-east-1
      STRUO_CACHE_READ_ONLY: ${{ github.event_name == 'pull_request' }}
```

Anyone who can write to a shared cache decides what others restore from it. The
last line therefore lets pull requests read results without publishing any. For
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
