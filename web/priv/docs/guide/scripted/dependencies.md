# Script Dependencies

A script often calls programs that have to be installed first, and each computer may have
a different version. Declare them as dependencies instead. Struo downloads the same
version for everyone, and the script runs again when that version changes.

## Declare a program

Declare the program in `struo.star`. This example uses [jq](https://jqlang.org/), which
its project publishes on GitHub:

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

Before the script starts, Struo gets jq ready and sets `$JQ_ROOT` to its directory. You
don't install anything, and other scripts don't see it.

For a program with download links on its own site, use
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

`struo query schema system_dependency` lists the names you can use. For a program that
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

A script with a `tool` line sees only its declared inputs and dependencies. This changes
how you write it:

- Use `sh` or `bash` as the interpreter. For Python or Node.js, write a short
  shell script that starts the interpreter from a dependency's directory.
- Call programs through a dependency's variable. Programs installed on your computer
  aren't available, but the shell's own commands are.
- On Linux, install [Bubblewrap](https://github.com/containers/bubblewrap).
  Without it, the script fails instead of running with full access.

These rules also apply when the script [runs remotely](/guide/infrastructure/remote-execution).

## Next steps

- [System Dependencies](/guide/graph/system-dependencies): more ways to declare one, and
  how other targets use it.
- [Inputs and Outputs](/guide/scripted/caching): the other lines a script can
  have.
