# `script_environment`

Prepares the programs that a [script](/guide/scripted/dependencies) requests
with `use` lines. Struo builds this directory for the machine that runs the script.

```starlark
script_environment(
    name = "programs",
    uses = [
        "node@22.24.0",
        "npm:vitest",
    ],
)
```

## Attributes

`uses` is a required list of strings. Include one Node version and zero or more
distinct npm packages.

Use `node@22.24.0` or `node@26.10.0` to select a Node distribution. Struo checks
its checksum. Both versions support Linux with glibc and macOS on x86-64 and arm64.

Use `npm:NAME` to get the commands of a direct dependency in the workspace root's
`package-lock.json` (version 2 or 3).

Struo checks the downloaded packages against their SHA-512 integrity values.
It uses the public npm registry, skips installation scripts and doesn't follow
workspace links. Choose packages that ship ready to run with Node. The package
files are private to the script's programs. They don't populate your project's
`node_modules`.

If a package is missing, add it to `package.json`. Run `npm install --package-lock-only`
and commit the lockfile. Struo stops before running the script if the lockfile is
absent or a required dependency is missing.

## Verbs and outputs

`struo build` produces an `artifact` directory. Its `bin` holds the commands.
The script's cache key covers the directory, including transitive dependencies.
