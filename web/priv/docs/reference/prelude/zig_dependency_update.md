# `zig_dependency_update`

A `zig_dependency_update` proposes changes to the dependencies in `build.zig.zon`, with the
hashes filled in. Declare one to add, update, or remove packages without working out hashes by
hand. Building it changes none of your files.

## Example

```starlark
zig_dependency_update(
    name = "update_dependencies",
    srcs = ["build.zig.zon"],
    updates = {
        "math": {"url": "https://example.com/math-1.2.0.tar.gz"},
        "local": {"path": "../local"},
    },
)
```

Build it, read `.struo/out/update_dependencies/proposed.zon`, and apply it:

```sh
struo build update_dependencies
struo edit sources --file .struo/out/update_dependencies/transaction.json --outputs .struo/out/update_dependencies
```

Add `--check` to the last command to see whether it would apply. It refuses when `build.zig.zon`
or the root `struo.star` changed since the proposal.

Print the complete starter, with its source files:

```sh
struo query example zig_dependency_update zig-dependency-update
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `build.zig.zon` | Package-relative manifest. List it in `srcs` |
| `updates` | map&lt;string,any&gt; | no | `{}` | Dependency name to the fields to change: `url`, `hash`, `path`, and `lazy` |
| `remove` | list&lt;string&gt; | no | `[]` | Names of dependencies to delete |
| `packages` | list&lt;string&gt; | no | `[]` | Names of dependencies to fetch again, including lazy ones |
| `zig` | string | no | `zig` on `PATH` | Zig command that fetches and checks sources |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_manifest_proposal` | The [`zig_manifest_proposal`](/reference/prelude/zig_manifest_proposal) with the result. Struo fills this in |

## Providers and verbs

The target emits `artifact`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

The default output is `transaction.json`. `proposed.zon` is beside it.

## What gets updated

Without `updates`, `remove`, or `packages`, Struo fetches every URL dependency that is not lazy
again. Lazy ones stay as they are unless you name them.

- Setting `path` removes the URL and hash, and setting `url` removes the path.
- `lazy` keeps its value when you leave it out. Changing only `lazy` fetches nothing.
- A `hash` you set must be the one Zig computes. Usually you leave it out.
- For a Git URL, Zig looks up the branch or tag, and Struo writes the URL of that commit.

The rest of the manifest keeps its text, comments, and line endings.

## URLs for local archives

Use `file:relative/archive.tar.gz` or `file:///absolute/archive.tar.gz`, and `path` for a
directory. Write a space as `%20`. Drive paths such as `C:/archive.tar.gz` need a `file:` URL
too.

An archive URL must not contain `..` or a backslash, also not in encoded form, because links
could make it point to another file. This rule does not apply to `path`.

Struo copies an archive from the workspace before it reads it. The proposal applies only while
that archive is unchanged.

## Caching

Struo fetches sources without a hash in every build, because the same URL can return something
new. That needs the network for remote URLs.
