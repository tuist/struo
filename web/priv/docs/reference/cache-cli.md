# Cache operations

Use `struo cache` to store blobs and record action results from your own
scripts and tools when they must look up or populate the Struo cache themselves.

[Annotated scripts](/guide/scripted/) are the usual way to cache automation,
because Struo owns the lookup, execution, and output restoration. Use manual
access when an existing tool must perform those steps itself or when you need
to inspect the cache.

Struo exposes two related stores:

- The blob cache stores bytes under their content digest.
- The action cache maps a digest of declared inputs to an exit code, captured
  streams, and optional output blobs.

An action result can therefore point to blobs without duplicating their bytes.

## Store and retrieve a blob

Put a file or standard input into the blob cache. The command prints its
[BLAKE3](https://www.blake3.io/) content digest:

```sh
digest=$(printf 'hello from Struo\n' | struo cache blob put)
printf '%s\n' "$digest"
```

Use that digest to check for the blob and retrieve it:

```sh
struo cache blob exists "$digest"
struo cache blob get "$digest"
```

`exists` exits with status zero when the blob is present and status one when it
is absent. With `--format json` or `--format toon`, it always exits with status zero
and reports whether the blob is present.

## Record an action result

The action cache derives its key from ordered input declarations. This Bash
script runs a project's npm tests and uses the same inputs for the lookup and the
write. Run it from the project root with dependencies installed
from `package-lock.json`. The first input distinguishes this test command from
other commands that read the same files. Add any other files or environment
variables that affect your tests.

```sh
#!/usr/bin/env bash
set -eu

node_version=$(node --version)
npm_version=$(npm --version)
inputs=(
  --input value:example.npm-test.v1
  --input "value:node=$node_version"
  --input "value:npm=$npm_version"
  --input src
  --input test
  --input package.json
  --input package-lock.json
)

if struo cache action get "${inputs[@]}" --if-success; then
  printf 'tests already passed for these inputs\n'
  exit 0
fi

npm test
struo cache action put "${inputs[@]}"
```

`put` records exit code zero by default. The next lookup succeeds only when the
same ordered inputs produce a cache hit whose recorded exit code is zero.

Use an output mapping when the result includes an artifact:

```sh
artifact_inputs=(--input src --input package-lock.json)
artifact_digest=$(struo cache blob put build/archive.tar)
struo cache action put "${artifact_inputs[@]}" \
  --output build/archive.tar="$artifact_digest"
```

Read the action result with `--format json` to obtain the output digest, then
pass that digest to `struo cache blob get` when restoring the artifact.

## Input declarations

| Declaration | Meaning |
| --- | --- |
| `<path>` | A file or directory. Directory entries are sorted before hashing. |
| `path:<path>` | An explicit path form for names that contain `:`. |
| `value:<text>` | A literal value. |
| `env:<NAME>` | An environment variable name and value. An unset variable contributes an empty value. |
| `-` | Standard input. It may appear once across all inputs. |

Input order is significant. Declaring `a` followed by `b` produces a different
key from declaring `b` followed by `a`.

## Command summary

| Command | Purpose |
| --- | --- |
| `struo cache blob put [<path>]` | Stores bytes from a file or standard input and prints the digest. |
| `struo cache blob get <digest>` | Retrieves bytes by digest. |
| `struo cache blob exists <digest>` | Checks whether a digest is present. |
| `struo cache action get --input <declaration> ...` | Looks up a result derived from ordered inputs. Exits with status zero on a miss too. |
| `struo cache action get ... --if-success` | Exits with status zero only for a hit whose recorded exit code is zero. |
| `struo cache action put --input <declaration> ...` | Records an action result and optional stream or output digests. |
| `struo cache action forget <digest>` | Removes an action result by its precomputed digest. |
| `struo cache stats` | Reports entry counts and local disk usage. |
| [`struo cache gc`](/reference/cli/cache/gc) | Shrinks the local cache to a size. |
| [`struo cache serve`](/reference/cli/cache/serve) | Runs an HTTP cache server. |

Blob reads and action lookups use the remote provider configured for the
workspace when the requested data is not available locally.

## Read next

- [Cache command reference](/reference/cli/cache): every flag and output
  format.
- [Remote cache](/guide/infrastructure/): share cache records with other
  machines while keeping the local workflow.
- [Scripts](/guide/scripted/): let Struo look up and restore results for you.
