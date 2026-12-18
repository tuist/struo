# Getting Started

Struo is an open-source, multi-language build system with action caching and
optional remote execution. Start with an existing script, derive targets from
a supported native project, or declare typed targets in `struo.toml`.

Install Struo, cache your first script, and restore its output from the local
cache. No account or remote service is needed for this example. Native project
support varies by ecosystem; check its guide before replacing a working build.

Already evaluating build systems? [Compare Struo with Bazel and Buck2](#compare-struo-with-bazel-and-buck2).

## Installation

Install the current release with [mise](https://mise.jdx.dev/):

```sh
mise use -g "github:tuist/struo@$(mise latest github:tuist/struo)"
mise exec -- struo --version
```

Use `mise use github:tuist/struo@...` without `-g` when a repository should
pin its own Struo version in `mise.toml`.

### Build From Source

Building from source is how you try unreleased changes, such as when testing
Struo on your own project to find gaps. The minimum supported Rust version is
1.100.1, which is also the repository's mise pin. On Linux, install `pkg-config`
and the development files for `libcap-ng` and ALSA:

```sh
sudo apt-get update && sudo apt-get install -y pkg-config libcap-ng-dev libasound2-dev
git clone https://github.com/tuist/struo.git
cd struo
mise trust
mise install rust
mise exec rust -- cargo build --locked --release --package struo-cli
./target/release/struo --version
```

Naming `rust` keeps mise from installing the other contributor tools.

The binary lands at `target/release/struo`. A source build reports version
`0.0.0`. The release build takes several minutes; on 4 vCPU it took about seven
and a half. `libasound2` must also be present on any Linux machine that runs
the resulting binary.

The remaining examples assume that mise is active in your shell. If it is
not, prefix each `struo` command with `mise exec --`.

## Run a cacheable script

Suppose a project packages its static site into an archive before deploying
it. Create a directory with the site sources and a place for the script. You
can also follow these steps in an existing repository:

```sh
mkdir struo-demo
cd struo-demo
mkdir -p scripts site/css
printf '<h1>Welcome</h1>\n' > site/index.html
printf 'h1 { color: tomato; }\n' > site/css/main.css
```

Save the following as `scripts/package-site.sh`:

```sh
#!/usr/bin/env -S struo exec -- bash
# struo input "../site"
# struo output "../build/site.tar.gz"
# struo cwd ".."

set -eu
mkdir -p build
tar -czf build/site.tar.gz -C site .
tar -tzf build/site.tar.gz
```

Make the script executable and run it:

```sh
chmod +x scripts/package-site.sh
./scripts/package-site.sh
```

The script lists the files in the archive, and the first invocation ends with
a trailer containing `cache miss`. Run the same command again:

```sh
./scripts/package-site.sh
```

The second trailer contains `cache hit`. Struo reused the recorded result and
restored the declared output without running the script body again.

### Restore a deleted output

Check that Struo restores the output, not just that it remembers the command
succeeded:

```sh
rm -r build
./scripts/package-site.sh
tar -tzf build/site.tar.gz
```

You should see another cache hit and the restored archive with the site files.

### Change an input

```sh
printf '<h1>Welcome back</h1>\n' > site/index.html
./scripts/package-site.sh
```

Struo reports a miss and packages the site again. Unchanged inputs reuse the
result, and changed inputs run the work again.

## Understand the script contract

The three `# struo` lines form the action contract:

- `input` tells Struo which files affect the result. A directory covers every
  file inside it.
- `output` tells Struo what to capture and restore.
- `cwd` chooses the working directory for the script.

The script itself is also part of the cache key, so changing either the script
or any file under its declared input runs the work again. Paths in these
headers are relative to the script's directory, which is why `../site` names
the directory at the repository root.

Correct reuse depends on an honest contract. Declare every file and environment
variable that affects the result, and every output you need restored. Struo
cannot infer a dependency that the script reads but does not declare. Do not
cache commands whose purpose is an external side effect, such as publishing a
release or sending a notification.

## Try an existing project

Check the [ecosystem guide](/guide/graph/ecosystems) for your project's native
format, prerequisites, and unsupported features. Struo can discover supported
Cargo, Swift Package Manager, Xcode, Mix, CMake, Nx, and Turborepo projects,
among others. Discovery reuses their definitions, not necessarily their native
dependency solver or execution behavior. Keep the required compiler and SDK
installed.

For a supported project, list what Struo discovered and build it:

```sh
cd path/to/project
struo query targets
struo build
```

Run `struo test` or `struo lint` when the discovered graph supports those
capabilities. A project without a lint target reports that none are available
rather than silently skipping analysis. The experimental
[Bazel adapter](/guide/graph/bazel) needs a pinned analysis bridge and does not
support graph-owned test or run execution; it is not a drop-in Bazel build.

`struo build`, `struo test`, and `struo lint` default to the workspace's own
targets. No `struo.toml` is created. Pass `--all` to include targets reached
through resolved dependencies. `struo lint --all` also lints vendored
third-party code, so pair it with `--fail-on error` to keep the output
manageable. The [Build Graph guide](/guide/graph/#start-from-a-native-project)
explains the default scope in detail.

Continue with the matching guide for [Rust](/guide/graph/rust),
[Swift Packages](/guide/graph/swift-packages),
[Xcode Projects](/guide/graph/apple/xcode), or [Bazel](/guide/graph/bazel) for
prerequisites, native dependency behavior, and limitations.

## Compare Struo with Bazel and Buck2

Choose Struo when your first goal is to reuse work from supported existing
project definitions or scripts without maintaining another set of build
targets. Start with one artifact, verify its inputs and outputs, and share its
cache before moving more work. Struo's advantage here is the adoption path,
not a claim that it builds faster than Bazel or Buck2.

[Bazel](https://bazel.build/start/bazel-intro) describes targets in `BUILD`
files. [Buck2](https://buck2.build/docs/about/why/) uses `BUCK` files and
Starlark rules. Both provide queryable, multi-language graphs and remote
execution. Teams can generate build definitions and migrate incrementally;
adopting either does not require a whole-repository rewrite on day one.

- **Existing project definitions:** Struo derives targets from supported native
  formats without parallel target declarations on those paths. Bazel and Buck2
  model targets with their build definitions and rules, potentially using generators.
- **Existing scripts:** Struo reads declared inputs, outputs, and environment
  from script headers. Bazel and Buck2 integrate commands through rules with
  declared dependencies and outputs.
- **Custom build behavior:** Struo offers explicit typed targets and Starlark
  target kinds when native adapters do not cover it. Bazel and Buck2 provide
  Starlark rules and toolchains for a graph you control.
- **Caching and remote execution:** All three need infrastructure configuration
  and compatible actions and toolchains. Struo configures shared cache and
  execution separately; provider constraints still apply.
- **Compatibility:** Struo's native adapters cover documented subsets, some
  experimental. Bazel and Buck2 coverage depends on the chosen language rules
  and toolchains. Validate native-tool parity before migrating to any of them.

Keep Bazel or Buck2 when you already have a reliable graph and remote
execution. A cache profile or a rule improvement can cost less than migration.
Bazel's established language-rule ecosystem can also be a better fit when
Struo lacks a required integration. Buck2 is worth evaluating when you want
to own the rules and toolchains for a remote-execution-first graph.

Struo is not a substitute for a required native feature its adapter does not
support. For example, the Cargo path does not provide release-profile parity,
and native Gradle discovery does not cover a multi-project Android build.
Keep that part of the native workflow, model a supported boundary explicitly,
or choose another build system. Wrapping a native command as a script does
not expose its internal compiler actions to Struo.

Compare the same project and toolchains with a cold cache, an unchanged repeat,
and a source edit. Include cache-transfer time, correctness and configuration
maintenance. No controlled Bazel or Buck2 performance comparison is claimed
here. For the next step, [cache one script](#run-a-cacheable-script), inspect
[your ecosystem](/guide/graph/ecosystems), or configure
[remote execution](/guide/infrastructure/remote-execution) for an eligible action.
For other build systems teams evaluate in Bazel's place, see
[Bazel alternatives, compared](/guide/bazel-alternatives).

## Optimize build and test runs

Build caching, test selection, and parallel scheduling solve different problems.
Use the smallest change that addresses the work your project repeats:

- **Reuse unchanged build work.** Cache actions whose declared inputs,
  environment, and tools determine their outputs. Share those results across
  developers, agents, and CI with a configured cache provider.
- **Select affected test targets.** Inspect a
  [test plan](/guide/graph/testing#plan-affected-tests-before-running) before
  running it. Default selection follows graph dependencies conservatively,
  selecting complete targets rather than assuming unrelated-looking tests
  are safe to skip. Unknown input ownership keeps tests in the plan.
- **Schedule supported tests across workers.** Struo keeps the native runner
  and uses supported file or case batches. Inspect each runner's discovery
  and filtering support before increasing concurrency. More workers can cost
  more startup time; [saved plans and CI shards](/guide/graph/testing#replay-saved-plans-on-ci-workers)
  are separate from sending build actions to a remote execution provider.

Do not assume every test result is cached or every test can run remotely.
For example, [discovered Mix tests](/guide/graph/elixir#confirm-caching) run on
every invocation and `struo test` stays local. Stateful or service-dependent
tests still need their services. Coverage-assisted selection is a separate,
[opt-in approximate mode](/guide/graph/testing#coverage-assisted-selection)
with history and Tuist prerequisites; retain regular full test runs.

Measure unchanged repeats and source changes separately, including discovery,
cache transfer, runner startup, total test time, and whether the expected tests
actually ran. Struo does not promise a speedup for every project, and this
guide does not establish a performance win over Bazel or Buck2.

## Next steps

- [Scripted automation](/guide/scripted/): cache existing repository scripts
  with minimal changes.
- [Build Graph guide](/guide/graph/): add targets, dependencies, and
  capabilities that Struo and coding agents can query.
- [Infrastructure](/guide/infrastructure/): share cache entries with your team
  or run actions on another machine.
- [Software development kits](/guide/sdk/): give application code direct
  access to Struo cache primitives.
