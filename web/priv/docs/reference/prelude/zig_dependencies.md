# `zig_dependencies`

A `zig_dependencies` target makes the packages in `build.zig.zon` available to your Zig targets,
which list it in `deps`. Struo reads which packages each package needs, then fetches and
compiles them one by one. Declare one per `build.zig.zon`. Fetching packages this way is
experimental.

## Example

```starlark
zig_dependencies(
    name = "zig_dependencies",
    srcs = ["build.zig.zon"],
    packages = ["math"],
)

zig_binary(
    name = "tool",
    srcs = ["src/**/*.zig"],
    deps = ["zig_dependencies"],
    main = "src/main.zig",
)
```

Print the complete starter, with its source files:

```sh
struo query example zig_dependencies zig-binary-with-package
```

The starter keeps its packages in the repository, so it needs no network.

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `manifest` | string | no | `build.zig.zon` | Package-relative `build.zig.zon` of the project |
| `resolver_inputs` | list&lt;string&gt; | no | `srcs` | Files Struo reads to resolve the packages. Include the manifests and build files of local packages |
| `vendor_dir` | string | no | `zig-pkg` | Directory with package sources. Any other value than the default names a directory you maintain yourself |
| `zig` | string | no | `zig` on `PATH` | Zig command that fetches and checks packages |
| `packages` | list&lt;string&gt; | no | `[]` | Names of the direct dependencies this target provides, including lazy ones. Empty selects all that are not lazy |
| `package_paths` | map&lt;string, string&gt; | no | `{}` | Local source directories to use instead, by dependency name or content hash |
| `module_paths` | map&lt;string, string&gt; | no | `{}` | Root module of a package, by dependency name or content hash |
| `package_deps` | map&lt;string, list&lt;string&gt;&gt; | no | `{}` | More Zig module targets a package imports, by dependency name or content hash |

Struo sets the attributes whose names start with `_`. Don't write them.

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_module`, `artifact` | The packages and their sources. Struo fills this in |

## Providers and verbs

The target emits `zig_dependency_set`.

| Verb | Output groups |
| --- | --- |
| `build` | none |

The target provides the selected packages that the root manifest names directly. Packages they
need are dependencies of those [`zig_package`](/reference/prelude/zig_package) targets.

## How packages are fetched

Each pinned package gets a [`zig_package_source`](/reference/prelude/zig_package_source) target.
It fetches the source with `zig fetch` and checks the hash, and writes to its own output
directory, not to the project's `zig-pkg`. Struo then reads the package's manifest and continues
with what it needs. A package whose hash differs from the pin fails.

A target can compile as soon as the packages it needs are ready. Depending on a set with every
package still waits for all of them, so declare several targets with different `packages` for
programs that need different ones. Packages without lazy dependencies anywhere below them can be
ready before unrelated downloads finish. The others wait until Struo knows the whole set,
because a package needed elsewhere can switch on a lazy one.

Two names with the same URL and hash share one download. The same package from two URLs is
downloaded twice but compiles as one module. A download is cached by its URL and the Zig
installation.

Sources in an existing `zig-pkg` directory are used, and hashed again. Struo does not check a
source directory that you maintain yourself under another `vendor_dir`.

Builds never change `build.zig.zon`. To propose a change, declare a
[`zig_dependency_update`](/reference/prelude/zig_dependency_update).

## Lazy dependencies

Struo fetches a lazy dependency only when you name it in `packages` or when something else needs
the same package. In the second case the lazy name works too, as long as it means the same
module. Name it in `packages` when its build file exports another module or when it needs its
own `module_paths` entry. Struo does not run `build.zig` to find out which lazy packages are
used.

## Local packages and archives

A `.path` dependency or a relative `file://` archive starts at the manifest that names it.
Inside a fetched package it must stay within that package. Use `package_paths` to read a package
from another directory.

The same relative path in two packages means two different packages.

## Missing hashes

A URL without a hash fails, and the error tells you to run `zig fetch <url>`. Add the hash it
prints to that entry. In Zig 0.16, `zig fetch --save` does not add a missing hash to an entry
that already exists.

## Module selection

A package's public module is the one its `build.zig` exports with `addModule` under the
dependency's name or the package's name, when that call contains the path as plain text.
Otherwise it is `src/root.zig`. When a package exports several modules and none has that name,
or computes the path, Struo asks for a `module_paths` entry.

Packages without a `build.zig.zon`, whose hash starts with `N-V-`, are fetched but provide no
Zig module. Use their files in another target, such as a
[`c_library`](/reference/prelude/c_library).

When a package's `build.zig` adds a module with `addOptions` or `addImport` that is not a
package, declare that module yourself, often with
[`zig_options`](/reference/prelude/zig_options), and list it in `package_deps`:

```starlark
package_deps = {"websocket": ["websocket_options"]},
```

## Queries and affected tests

Queries and affected-test selection never download anything. They work from what an earlier
build found, and fail when that is missing or out of date. Run `struo build` first.

Every file of a package is an input of its target, including those that `@embedFile` reads. A
change to the root manifest can select more tests than strictly needed.

## Very large package sets

A project can have up to 10,000 packages that differ in source or options. While it finds
fetched packages, Struo also allows itself 1,024 complete and 1,024 partial looks at the graph
per session, and can reach that limit first. When the partial ones run out, it waits for more
downloads before each look. Cancelled and retried attempts count.
