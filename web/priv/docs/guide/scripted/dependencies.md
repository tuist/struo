# Script Dependencies

If a script works on your computer but a teammate gets “command not found,” declare the missing tool in the script. Struo can get the same version for both of you.

For a script that runs tests with `vitest run`, declare both Node.js and Vitest:

```sh
# struo use "node@22.24.0"
# struo use "npm:vitest"
```

List Vitest in your project's own `package.json` so it's a direct dependency. Struo downloads Node.js and the version of Vitest in `package-lock.json`.

::: cards
- folders [Declare a script’s tools](/reference/prelude/script_environment): Let your agent check which tools a script expects to find on your computer.

  Find a script that relies on an installed tool. Check all the commands it calls against the tool lookup rules at https://struo.run/docs-markdown/reference/prelude/script_file and supported versions at https://struo.run/docs-markdown/reference/prelude/script_environment. If a command would disappear from PATH or a version or lockfile would have to change, explain the options before editing. Otherwise declare the tool locally, run the script only if safe, and compare its output before and after. Report anything still required on the host.
:::

<!-- reference -->

Use `# struo use` for Node.js and npm commands. For a tool you declare in
`struo.star`, use `# struo tool` to make its directory available to the script.

## Run an npm command

npm records the exact versions of your project's packages in a lockfile called
`package-lock.json`. If it lists Vitest as a direct dependency of your project,
save this as `test.sh` beside the lockfile. This example has self-contained tests in `tests/`.

```sh
#!/usr/bin/env -S struo exec -- sh
# struo use "node@22.24.0"
# struo use "npm:vitest"
# struo input "tests/"

vitest run
```

Run `struo exec -- sh test.sh`. The first `use` line gets Node. The second gets
Vitest and the packages it depends on, at the versions in the lockfile. You don't
need Node or npm installed to run the script. On Linux, install Bubblewrap first.

Run it again. If the script, its tests and its tools are unchanged, Struo
replays the previous output. Look for `struo: cache hit`. A teammate or a CI job
using the same [shared cache](/guide/infrastructure) can reuse that result too.

If your tests import code from `src/` or use `vitest.config.ts`, add
`# struo input "src/"` or `# struo input "vitest.config.ts"` for each one
they read. Otherwise an edit there won't trigger a run.

To send a cache miss to a [remote worker](/guide/infrastructure/remote-execution),
add `# struo remote "workers"`, replacing `workers` with your provider's name.
Struo chooses Node and the native packages for the worker.

See [script environments](/reference/prelude/script_environment) for supported
versions and how to fix a missing lockfile entry.

## Use a GitHub release

[jq](https://jqlang.org/) is a command-line tool for reading and transforming JSON.
Its maintainers publish it on GitHub. To let Struo download it for your script,
declare the release in `struo.star`:

```starlark
github_release(name = "jq", repository = "jqlang/jq")
```

Pin its version. This writes the version and its checksums to `struo.lock/`, which you
commit:

```sh
struo lock
```

Then name it in a `tool` line. This `last.sh` saves the last entry of a JSON file:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo tool "jq"
# struo input "entries.json"
# struo output "last.txt"

"$JQ_ROOT/jq" --raw-output 'last' entries.json > last.txt
```

Before the script starts, Struo downloads jq and sets the environment variable
`JQ_ROOT` to the directory containing it. The script uses `$JQ_ROOT/jq` to run
that copy of jq.

For a tool with download links on its own site, use
[`http_release`](/guide/graph/system-dependencies#programs-from-other-sites) instead.

## Use a package from Nixpkgs

Struo pins a few packages from [Nixpkgs](https://github.com/NixOS/nixpkgs), a large
collection of software. You don't need Nix on your computer. Name the package in
`struo.star`. The version is part of the name, so there is nothing to lock:

```starlark
system_dependency(name = "suffixes", package = "publicsuffix-list-2024-10-25")
```

This one holds the [public suffix list](https://publicsuffix.org/), the domain endings
such as `co.uk` that people can register names under. A script uses it like any other
dependency:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo tool "suffixes"
# struo output "suffixes.txt"

while read -r line; do
  case "$line" in
    //*) ;;
    *.uk) echo "$line" ;;
  esac
done < "$SUFFIXES_ROOT/share/publicsuffix/public_suffix_list.dat" > suffixes.txt
```

`struo query schema system_dependency` lists the names you can use. For a tool that
isn't there, `github_release` is usually the simplest choice. You can also
[pin another package yourself](/reference/modules/#system-dependencies) if it needs no
other Nix packages to run.

## Use something your project builds

A `tool` line can name any target that provides a directory of files, as the ones above do.
A `genrule` doesn't, and Struo says that the tool `must provide an artifact root`.
To use a file that a `genrule` writes, do the script's work in another `genrule` that
[depends on it](/guide/graph/#connect-targets-with-dependencies).

## Know the variable's name

Struo takes the last part of the target's name, writes it in capitals, replaces
dots and hyphens with underscores, and adds `_ROOT`. `tools/my-generator`
becomes `$MY_GENERATOR_ROOT`.

If two dependencies end up with the same name, choose one yourself:

```sh
# struo tool "OTHER_ROOT=other/my-generator"
```

## Write the script for a closed environment

When you declare a dependency with `use` or `tool`, the script runs in a
**closed environment**. The shell no longer searches your computer's usual
directories for commands. That way, a tool you happen to have installed can't
silently take the place of one you forgot to declare.

- Use `sh` or `bash` as the interpreter. For Python or Node.js, write a short
  shell script that starts the interpreter from a dependency's directory.
- With `use`, call the command by name. With `tool`, use its directory variable.
  Shell builtins work, but `cp`, `sed` and `git` aren't on the search path.
- Don't combine `use` with `fingerprint` or `env "PATH"`. Fingerprint commands
  run on the host. Struo already compares the tools it prepares for the script.
- On Linux, install [Bubblewrap](https://github.com/containers/bubblewrap).
  Without it, the script fails instead of running with full access.

These rules also apply when the script [runs remotely](/guide/infrastructure/remote-execution).

## Next steps

- [Connecting Scripts](/guide/scripted/connecting): use the output of one script in another.
- [System Dependencies](/guide/graph/system-dependencies): more ways to declare one, and
  how other targets use it.
- [Inputs and Outputs](/guide/scripted/caching): the other lines a script can
  have.
