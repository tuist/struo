# Target kind schema

A target kind's schema says what a target of that kind may set, which dependencies it accepts and
which commands work on it. [`struo query validate-workspace`](/reference/cli/query/validate-workspace)
checks every target against it. People and agents read it with [`struo query schema`](/reference/cli/query/schema) or over the
[Model Context Protocol](/reference/mcp), so they can use your kind without reading its code.

You write the schema as the arguments of `target_kind`.

`rule(...)` is another name for `target_kind(...)` and takes the same options.

| Option | Type | Default | Meaning |
| --- | --- | --- | --- |
| `kind` | string | exported symbol name | Name in results and queries |
| `docs` | string | `""` | Short description |
| `attrs` | list | `[]` | [`attr(...)`](#attributes) declarations |
| `deps` | list | `[]` | [`dep(...)`](#dependency-roles) declarations. A role with an empty provider list accepts any target; an undeclared role accepts none |
| `providers` | list of strings | `[]` | Names of the fields this kind can return |
| `verbs` | list | `[]` | [`verb(...)`](#verbs) declarations, one per command the kind supports |
| `tools` | list | `[]` | [`tool(...)`](#tool-requirements) declarations |
| `examples` | list | `[]` | [`example(...)`](#starter-examples) declarations |
| `source_references` | list | `[]` | [`source_reference(...)`](#adapt-a-rule-from-another-tool) declarations |
| `impl` | function | `None` | Takes [`ctx`](/reference/modules/context), declares actions and returns a dictionary of provider fields |
| `resolver` | function | `None` | Takes a [restricted `ctx`](/reference/modules/resolvers) and returns more targets while the graph loads |
| `resolver_metadata_only` | bool | `False` | The resolver only returns `attrs`; see [A resolver that only returns attributes](#a-resolver-that-only-returns-attributes) |
| `lock` | string | `None` | Directory name under `struo.lock` for the pins of this kind's resolver, such as `"crates"`; see [Pin dependencies](/reference/modules/resolvers#pin-dependencies-with-struo-lock) |
| `lock_per_target` | bool | `False` | Give each target its own pin file, so several can share a directory. Needs `lock` |
| `lock_name_fold` | string | `None` | For `lock --update`, lowercase ASCII package names and replace each run of these separators with the first separator. Needs `lock`. By default names match exactly |
| `accepts_ready_dependencies` | bool | `False` | Start before dependencies have finished; see [Start before dependencies finish](#start-before-dependencies-finish) |

Modules written before `verb` existed keep working: `capabilities`,
`capability(...)`, `enables_capability`, `default_capability` and
`ctx["capability"]` mean the same as `verbs`, `verb(...)`, `enables_verb`,
`default_verb` and `ctx["verb"]`.

## Attributes

Six names already have a meaning on every target: `srcs`, `deps`, `dependencies`,
`visibility`, `target_compatible_with` and `exec_properties`. Don't declare an attribute
with one of them. Every kind accepts `srcs`, for example, and your implementation reads it
from [`ctx["srcs"]`](/reference/modules/context). If your kind needs sources, check
`ctx["srcs"]` in the implementation. Struo rejects a kind that declares a required `srcs`.

`attr(name, ty, ...)` declares one attribute:

| Option | Default | Meaning |
| --- | --- | --- |
| `required` | `False` | Validation fails when the attribute is missing |
| `default` | `None` | Text shown in the schema, written as a string such as `"[]"`. It is not inserted at run time, so use `ctx["attr"].get(...)` with a fallback |
| `docs` | `""` | Description |
| `configurable` | `True` | Set `False` to reject `select` and `concat` |
| `implemented` | `True` | Set `False` for an attribute that should be listed but does not work yet. Setting it reports `unimplemented_attr` |
| `allowed_values` | `[]` | The only accepted values, for a `string` or `target` attribute |
| `disallowed_values` | `[]` | Rejected values, compared without surrounding whitespace |
| `required_unless` | `None` | Another attribute that can be set instead. At least one of the two is required, and both may be set |
| `enables_verb` | `None` | A verb that exists only on targets where this `bool` attribute is true |
| `enables_provider` | `None` | A provider that exists only on targets where this `bool` attribute is true or this `string` attribute is not empty |

| Type | Accepts |
| --- | --- |
| `string`, `bool`, `int`, `float` | A value of that type |
| `list<T>` | A list of any type in this table, such as `list<string>` |
| `map<string, T>` | A table with string keys, such as `map<string, string>` or `map<string, any>` |
| `target` | A target reference, written like a dependency. Validation of the whole workspace checks that it exists |
| `package_relative_path` | A literal path inside the package with `/` separators. Absolute paths and `.` or `..` segments are rejected. The file does not have to exist |
| `any` | Any value. Your kind must check it |

A missing required attribute, an unknown attribute, an attribute with `implemented = False` or a
wrong value stops the build before your implementation runs. The error names the first problem and
suggests a repair. To list every problem in the workspace, run `struo query validate-workspace`. It
also reports an attribute you declare with a type that is not in this table, which a build does not
check.

A configurable attribute arrives in `ctx["attr"]` unresolved, as
`{"select": {...}}` or as `{"concat": [...]}`, whose parts are lists and selects
of lists to join. Read it with `_configured_attr(ctx, name, default)`.

`enables_verb` needs a `bool` attribute, and `enables_provider` a `bool` or
`string` attribute, both with `configurable = False`. The kind still declares the
verb and provider. An omitted attribute uses its default, or false for a `bool`
and empty for a `string`:

```starlark
genrule_like = target_kind(
    attrs = [attr(
        "executable",
        "bool",
        configurable = False,
        enables_verb = "run",
        enables_provider = "struo_executable",
    )],
    providers = ["files", "struo_executable"],
    verbs = [verb("build", ["default"]), verb("run", ["default"])],
    impl = _genrule_like_impl,
)
```

## Dependency roles

`dep(name, expected_providers, docs = "", ...)` declares a role. A target fills
the `deps` role with `deps = [...]` and other roles under
`dependencies`.

| Option | Default | Meaning |
| --- | --- | --- |
| `min_count`, `max_count` | `0`, `None` | How many targets the role takes |
| `waits` | `True` | Set `False` for targets that must finish before the build succeeds but that this target does not read. It starts without them and receives none of their fields or outputs |
| `attribute` | `False` | The role is written as the attribute of the same name. Each entry names a target, and the attribute keeps its value |
| `forwards` | `False` | This target stands for the role's targets. Selecting it selects them, and depending on it depends on them. A cycle fails graph loading |
| `inherits` | `False` | This target also gets the dependencies of the role's targets |
| `host` | `False` | The role's targets run during the build, so they are built for this computer |
| `default_verb` | `None` | Fill an empty `attribute` role with every other target in the package that has this verb, except targets labeled `manual` |
| `label_filter` | `None` | Name of an attribute that lists labels to filter the role by |

For example, this role takes exactly one target:

```starlark
dep("deps", ["application"], min_count = 1, max_count = 1)
```

More about four of these options:

- `inherits` copies dependencies when the graph loads, in every role this kind
  declares, placed before the target's own entries and without duplicates. Roles
  this kind lacks are skipped, and so are the target itself and the targets in the
  inheriting role. It goes one level deep. Copied dependencies behave like
  ordinary ones in queries, affected-test selection and visibility checks.
- `host` matters when the configured platform differs from this computer. The
  role's targets and their dependencies then use this computer's operating system
  and architecture. They keep the platform's flags and `--config token=` values
  but not its tokens. A target that a resolver generated, or that does not load
  for this computer, keeps the configured platform.
- `label_filter` keeps a target when its `labels` hold every plain or `+` entry
  and none of the `-` entries. If the kind declares a string attribute named
  `size`, its value or default counts as a label.
- `default_verb` and `label_filter` apply before forwarding. Targets whose kind
  forwards, such as a nested `test_suite`, stay as they are.

## Verbs

`verb(name, output_groups, requires_outputs = [])` declares a command the kind
supports.

- `name` is the command, such as `build`, `lint`, `run`, `test`, `artifact`,
  `metadata`, `test-discovery` or `affected-inputs`.
- `output_groups` names the groups of outputs the command offers.
- `requires_outputs` names output groups that must be built first.

## Start before dependencies finish

Set `accepts_ready_dependencies = True` only when the implementation reads
dependency fields as descriptions, and never opens or probes the files they name.
Struo may then analyze the target before a dependency finishes. Declare every
generated file in the `inputs` of the action that reads it, including actions
declared by a [planner](/reference/modules/deferred#declare-actions-during-a-build). Struo waits for those files
before it runs the action.

The dependency can offer files early in two ways:

- [`ready_outputs`](/reference/modules/actions#release-an-output-early) on `run_action`, for a file that is
  complete while its command still runs.
- The provider field `action_completion_outputs`, a list of declared output paths
  that consumers may read as soon as the action that writes them finishes, without
  waiting for the target's other actions.

`action_completion_outputs` works for outputs of command and file-write actions
that are not `intermediate`. A path that overlaps another action's outputs,
argument files, writes or cleanup waits for the whole target, and so does every
path of a target that uses `expand_actions`. If the dependency fails later, the
build still fails.

## A resolver that only returns attributes

With `resolver_metadata_only = True`, the resolver returns only `attrs`.
`ctx["files"]` is empty, because Struo does not read `srcs` or `resolver_inputs`
for it. It cannot add targets, dependencies or deferred work, and it does not
claim nested native projects.

A resolver or a deferred callback can emit targets of such a kind. The code that
emits one must supply its attributes, because its resolver does not run.

## Generated sources

A kind that produces files for other targets lists `files` in `providers` and
returns a `files` key: the workspace-relative paths of those files, in order.
`genrule` returns its `outs`, and `filegroup` returns the files its `srcs` match
plus the files of the targets it names.

To accept targets in `srcs`, declare a `srcs` role that requires `files`:

```starlark
deps = [dep("srcs", ["files"], "Targets whose files are compiled as sources.")]
```

An entry of `srcs` without `*`, `?` or `[` that names a target, such as `./gen`,
`../tools/gen` or `tools/gen`, becomes a dependency in the `srcs` role and leaves
`srcs`. Selects and concats resolve first, so a branch can name a target.
Queries, visibility and affected-test selection treat it like any other
dependency.

During analysis, the `files` of every `srcs` dependency are appended to
`ctx["srcs"]`, and `glob()` returns each of them even though it does not exist
yet. An implementation that expands `ctx["srcs"]` with `glob()` and declares the
result as inputs needs no other change. `glob()` does not match generated files by
pattern. The dependencies' fields are in `ctx["deps_by_role"]["srcs"]`.

A kind that returns `files` may also return `source_tree_paths`, which maps each
generated file to the workspace path it stands for. Use it when a compiler finds
files relative to each other: copy the sources under one directory at these paths.

| Diagnostic | Reported when |
| --- | --- |
| `ambiguous_source` | An entry names both a target and an existing file |
| `unsupported_source_target` | The target's kind declares no `srcs` role |
| `incompatible_dependency_provider` | The named target does not return `files` |
| `missing_source` | A literal entry matches neither a file nor a target |

## Tool requirements

`tool(name, executables = [], expose = [])` says that a kind needs a program that is
installed on the computer or listed in the project's `mise.toml`. To let a project
declare the program in `struo.star` instead, add a
[dependency role](#dependency-roles) that accepts `struo_executable`, which
[`github_release`](/reference/prelude/github_release) provides.

```starlark
rust_binary = target_kind(
    docs = "Builds a Rust executable.",
    tools = [tool("rust", executables = ["rustc"], expose = ["bin", "lib"])],
    verbs = [verb("build", ["binary"])],
    impl = _rust_binary_impl,
)
```

| Option | Default | Meaning |
| --- | --- | --- |
| `name` | | Key in `mise.toml` |
| `executables` | `[name]` | Commands the kind may run |
| `expose` | `[]` | Subpaths of the tool's install directory that a sandbox may read |

`expose` applies when an agent or a sandbox sees only part of the computer.
Without it, the sandbox sees the executable alone. The install directory is the
one above the directory that holds the executable, after following symbolic
links. Entries are relative and cannot contain `..`. An entry that resolves
outside the install directory is refused, and so is one below a directory that
other software shares, such as `/usr/local`. A tool under a system path that the
sandbox already shows needs no entry. Expose the directories a tool runs from,
never a home directory that holds credentials.

`struo query schema` and `struo query targets` list the requirements. Before a
build, Struo looks for each executable in the workspace's tool environment and
installs a missing tool. If the workspace has no version, it uses the one on the
computer. You do not need to install mise. Struo downloads a fixed version and
checks its checksum. Your personal mise configuration has no effect on actions.

## Starter examples

`example(...)` points at a small workspace that people and agents can copy. The
example is a real directory with its manifest and sources.

| Option | Default | Meaning |
| --- | --- | --- |
| `slug` | | Identifier |
| `name` | | Title |
| `use_when` | | When to choose this example |
| `path` | `examples/<slug>` | Directory, relative to the module's package and inside it |
| `platforms` | `[]` | Platforms the example runs on |
| `entrypoint` | `None` | The kind of the target the example declares, when the advertised kind only appears after a build expands a [deferred graph](/reference/modules/deferred#add-targets-during-a-build-experimental), or during a `struo run` for an event |

```starlark
examples = [
    example(
        "stamp-minimal",
        name = "One stamped file",
        use_when = "You want to write a version into a text file.",
    ),
]
```

Paths are checked when the schema loads. The files are read when someone asks for
the example:

```sh
struo query target-kinds
struo query schema apple_library --format json
struo query example apple_library apple-library-minimal --format json
```

`query schema` returns each example's `slug`, `name` and `use_when`.
`query example` adds `files`, a list of records with `path` and either `contents`
for text or `contents_base64` for binary files. The matching Model Context Protocol
tools are `struo_list_target_kinds`, `struo_query_schema` and
`struo_query_example`.

## Adapt a rule from another tool

You can write a kind that does the useful part of a rule or plugin from another
build system. Fetch the original first:

```sh
struo query external-source https://example.com/rules/write_file.star --format json
```

This accepts public HTTPS text, does not follow redirects and returns at most the
requested number of bytes. Point it at the raw file. The result includes a digest
of the content.

Record where the kind came from with
`source_reference(system, symbol, url, use_when, content_digest = None)`:

```starlark
generated_text = target_kind(
    docs = "Generates one text file from declared lines.",
    attrs = [
        attr("output", "string", required = True, configurable = False),
        attr("lines", "list<string>", required = True),
    ],
    providers = ["generated_file"],
    verbs = [verb("build", ["default"])],
    source_references = [
        source_reference(
            "Example Build",
            "write_file",
            "https://example.com/rules/write_file.star",
            "Replicate the requested generated-file node and no unrelated graph nodes.",
            content_digest = "digest returned by the fetch",
        ),
    ],
    impl = _generated_text_impl,
)
```

The reference is a description and runs nothing. Later, fetch the source again and
compare digests to see whether your kind needs an update. Set `content_digest`
only after a complete fetch, and leave it out for a documentation page.

Translate only what the requested command needs. Run tools directly with argument
lists, and declare inputs and outputs. Validate the module, then the workspace
with `struo query validate-workspace`, before you run it.
