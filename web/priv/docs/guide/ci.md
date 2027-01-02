# CI

Your CI service already runs commands on every change, and Struo's are commands like any other. Put `struo build` and `struo test` in the job you have. Nothing about your targets changes, so a failure in CI is one you can repeat on your computer with the same command.

A fresh CI machine has nothing to reuse, though, so a job that only runs those two does all the work every time. This page starts there, then shares results between machines and leaves out the tests a change can't affect.

## Run Struo in a job

This GitHub Actions workflow installs Struo and checks every pull request and every push to `main`:

```yaml
name: CI

on:
  pull_request:
  push:
    branches: [main]

permissions:
  contents: read

jobs:
  check:
    runs-on: ubuntu-latest
    env:
      STRUO_VERSION: "4.13.1"
    steps:
      - uses: actions/checkout@v6
        with:
          fetch-depth: 0
      - name: Install Struo
        run: |
          mkdir -p ~/.local/bin
          curl -fsSL "https://github.com/tuist/struo/releases/download/$STRUO_VERSION/struo-$STRUO_VERSION-x86_64-unknown-linux-gnu.tar.gz" | tar -xz -C ~/.local/bin
          echo "$HOME/.local/bin" >> "$GITHUB_PATH"
      - run: struo build
      - run: struo test
```

Use the commands that work on your computer. `struo build` stops with an error if nothing in your project can be built, so leave it out when you only have tests. If you declared your tests in `struo.star`, write `struo test --all`, because plain `struo test` can leave them out, or find no tests at all, when the repository also has a native project or a GitHub workflow.

Use the same version of Struo in CI and on your team's computers. The job also needs the compilers and runtimes your project uses, such as Rust or Node.js, unless Struo [downloads them](/guide/tools). Keep any other checks you have where they are.

On another service, such as Buildkite or GitLab, run the same install, build and test commands in a normal step.

## Share a cache

With a shared cache, a job can download what an earlier job already built. Name a place for the results in `struo.star`. This example uses an HTTP cache server:

```starlark
infrastructure(
    name = "team_cache",
    kind = "http_cache",
    url = "https://cache.example.com",
    auth = {"kind": "bearer", "token_env": "BUILD_CACHE_TOKEN"},
)

use_infrastructure(cache = {"provider": "team_cache"})
```

The first call describes the server and gives it a name you choose. The second one selects it. It can also be a storage bucket or a hosted service, and [the list of providers](/guide/infrastructure/#available-providers) says what each needs to sign in.

If CI changes one app, it now downloads the unchanged libraries and builds only the app. Your own computer can reuse what CI built too, when both have the same operating system and architecture.

A restored result holds only the outputs a target declares. A target that
installs a tool on the computer leaves nothing on the next one, so
[make the tool an output](/reference/prelude/genrule#install-a-tool) or install
it in a workflow step before Struo runs.

## Give CI access

Whoever can write to the cache decides what everyone else gets from it. So let only trusted jobs write, such as the ones for your protected `main` branch, and let pull requests read. Keep two tokens in your CI service's secrets, one of which the server limits to reading, and add this to the job's `env`:

```yaml
      BUILD_CACHE_TOKEN: ${{ github.event_name == 'push' && secrets.CACHE_WRITE_TOKEN || secrets.CACHE_READ_TOKEN }}
      STRUO_CACHE_READ_ONLY: ${{ github.event_name == 'push' && '0' || '1' }}
```

`STRUO_CACHE_READ_ONLY` only tells Struo not to upload. Code in the pull request could unset it, so the limit that protects you is the one on the token. If your server can't make a token that only reads, don't give pull requests one.

Someone who can push a branch to your repository can also edit this workflow in a pull request, and ask for the write token. To prevent that, store the token in a [GitHub environment](https://docs.github.com/en/actions/how-tos/deploy/configure-and-manage-deployments/manage-environments) that only `main` can use. Then run the pushes to `main` in a job of their own, and name the environment in that job with `environment:`.

Pull requests from forks get no secrets from GitHub. Struo then warns that `BUILD_CACHE_TOKEN` is missing and uses only the local cache.

To check that sharing works, run the trusted job, then run the same commit again on a fresh machine. Targets should say `cached`, and scripts `cache hit`. Some kinds of test always run, such as `node_test`, so check with a build or a script. If it builds again, look for a warning about signing in, then [find out what was different](/guide/memory/evidence). For a script, compare the [versions of the programs it uses](/guide/scripted#share-results-between-computers).

## Run only the affected tests

Struo knows which targets use each file, so it can run only the tests that a change can affect. Tell it which files changed. In the workflow above, replace the `struo test` step with these two:

```yaml
      - name: Test what the pull request affects
        if: github.event_name == 'pull_request'
        shell: bash
        run: |
          git diff --name-only --no-renames -z "origin/$GITHUB_BASE_REF...HEAD" |
            sed -z 's/^/--changed-path=/' > "$RUNNER_TEMP/changed"
          if [ ! -s "$RUNNER_TEMP/changed" ]; then echo "No file changed"; exit 0; fi
          xargs -0 struo query affected-tests < "$RUNNER_TEMP/changed" | tee "$RUNNER_TEMP/affected"
          if grep -qx 'affected tests: none' "$RUNNER_TEMP/affected"; then exit 0; fi
          xargs -0 struo test < "$RUNNER_TEMP/changed"
      - name: Test everything
        if: github.event_name == 'push'
        run: struo test
```

The first step asks which tests are affected before it runs any, because `struo test` reports an error when there are none. `--no-renames` lists the old path of a moved file as well as the new one. `shell: bash` makes the step fail if Git can't compare the two commits. If your project needs `struo test --all`, write it in the step named `Test everything`.

Struo can only leave out a test if the target lists the files it reads in `srcs`, which every kind of target accepts. A changed file that no target lists, such as a page of documentation, selects every test. [Test selection](/guide/graph/test-selection) explains how to prevent that. If what's left is still slow, [divide it between several jobs](/guide/graph/test-sharding).

## Let your project decide what runs

Everything above puts the rules in the CI service's own file, where a pull request can edit them along with the code. A [trigger](/guide/infrastructure/triggers) puts them in `struo.star` instead, and CI follows the copy in a commit you approved.

Triggers are experimental, and their runs don't use a shared cache. Stay with the workflow above unless you need what they add. If you do, [Triggers in CI](/guide/infrastructure/triggers/ci) has a complete setup for GitHub Actions and one for Buildkite.

## Read next

- [Remote execution](/guide/infrastructure/remote-execution): move slow work off the CI machine, once jobs share a cache.
- [Test sharding](/guide/graph/test-sharding): divide a long test run between several jobs.
- [What ran](/guide/memory/evidence): find out why a job built something again.
