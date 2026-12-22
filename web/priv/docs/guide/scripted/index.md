# Cache Existing Scripts with Struo

Keep your script and add a few comment lines that say what it reads and writes.
Struo then runs it only when one of those things changes.

A script is a good fit when one command already does the job, such as generating
code, packaging files, building assets, or preparing test data. It works with
any language and needs no `struo.toml`.

## Cache a script you already have

Say your project builds its frontend with npm. Save this as
`scripts/build.sh`:

```sh
#!/usr/bin/env -S struo exec -- bash
# struo input "../src/"
# struo input "../package.json"
# struo input "../package-lock.json"
# struo output "../dist/"
# struo fingerprint "node --version"
# struo cwd ".."

npm run build
```

Make it executable and run it twice:

```sh
chmod +x scripts/build.sh
./scripts/build.sh
./scripts/build.sh
```

The first run ends with `cache miss` and builds the project. The second ends
with `cache hit` and restores `dist/`.

The lines at the top tell Struo what matters to the result:

- `input` names a file, directory, or pattern that the script reads.
- `output` names what to save and restore.
- `fingerprint` runs a short command and compares what it prints, so a new
  Node.js version builds again.
- `cwd` sets the directory the script runs in.

Paths start from the script's own directory. The script file itself is always an
input.

Everything else about the script stays the same. You can still call it from a
`Makefile`, an npm script, or CI.

## Check what Struo understood

Ask Struo to read the lines without running the script:

```sh
struo query script scripts/build.sh
```

```text
valid script: scripts/build.sh
runtime: bash
inputs: ../src/, ../package.json, ../package-lock.json
outputs: ../dist/
fingerprints: node --version
cwd: ..
```

A misspelled name after `struo` is reported here, with the one you probably
meant. Check that every line you wrote is in the list: a line that doesn't start
with `# struo` is an ordinary comment.

## When to use a build target instead

Move from a script to a [target](/guide/graph/) when several other parts need
its result, or when you want Struo to list and select individual tests. For
projects such as Cargo, Go, or Xcode, Struo already
[finds the targets](/guide/graph/ecosystems), so you don't need a script for
their builds.

## Next steps

- [Inputs and Outputs](/guide/scripted/caching): environment variables, scripts
  that depend on other scripts, and sharing between computers.
- [Check a Script](/guide/scripted/checks): find an input you forgot.
- [Use Struo in CI](/guide/ci): reuse script results in CI.
