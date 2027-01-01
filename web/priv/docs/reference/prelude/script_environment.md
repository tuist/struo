# `script_environment`

A `script_environment` is a directory with the programs that a
[script](/guide/scripted/dependencies) asks for in its `use` lines, built for the machine that
runs the script. Struo creates it for you. Declare one only when another target needs the same
programs.

## Example

```starlark
script_environment(
    name = "programs",
    uses = [
        "node@22.24.0",
        "npm:vitest",
    ],
)
```

`npm:vitest` needs a `package-lock.json` in the workspace root that contains `vitest`.

Print the complete starter, with its source files:

```sh
struo query example script_environment script-environment
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `uses` | list&lt;string&gt; | yes |  | One Node.js version and any number of distinct npm packages |

Use `node@22.24.0` or `node@26.10.0` to select a Node distribution. Struo checks its checksum.
Both versions support Linux with glibc and macOS on x86-64 and arm64.

Use `npm:NAME` to get the commands of a direct dependency in the workspace root's
`package-lock.json` (version 2 or 3).

Struo checks the downloaded packages against their SHA-512 integrity values. It uses the public
npm registry, skips installation scripts and doesn't follow workspace links. Choose packages
that ship ready to run with Node. The package files are private to the script's programs. They
don't populate your project's `node_modules`.

If a package is missing, add it to `package.json`. Run `npm install --package-lock-only` and
commit the lockfile. Struo stops before running the script if the lockfile is absent or a
required dependency is missing.

## Providers and verbs

The target emits `artifact`.

| Verb | Output groups |
| --- | --- |
| `build` | `default`, `artifact` |

The result is a directory whose `bin` holds the commands. The script's cache key covers the
directory, including the dependencies of the packages.
