# Modules

A module is a Starlark file, ending in `.star`, that adds target kinds to a
project. A target kind has a schema that says what a target may set, an
implementation that declares the commands to run, and sometimes a resolver that
adds targets from a lockfile or another native manifest. Built-in kinds and your
own use the same functions, so you can add a kind without changing Struo.

This page lists every function, field and option. To learn by building one, start
with [Write your own target kind](/guide/graph/starlark#write-your-own-target-kind).

| To look up | Read |
| --- | --- |
| How Struo finds modules, and which helpers they can call | [Loading Project Modules](#loading-project-modules) |
| `target_kind`, `attr`, `dep`, `verb`, `tool` | [Target Kind Schema](#target-kind-schema) |
| `example`, `source_reference` | [Starter Examples](#starter-examples), [External Rule Assimilation](#external-rule-assimilation) |
| `ctx` fields and errors | [Implementation Context](#implementation-context) |
| `run_action` and the file, archive and download actions | [Actions](#actions) |
| Fields that other targets and commands read | [Providers](#providers) |
| Reading the computer, matching files, decoding data | [Host Globals](#host-globals) |
| `transitive_set` | [Transitive Sets](#transitive-sets) |
| `secret` and its sources | [Secrets](#secrets) |
| Adding targets from a lockfile or native project | [Dependency Resolver Contract](#dependency-resolver-contract), [Native Project Discovery Contract](#native-project-discovery-contract) |
| `defer_graph` | [Deferred graph discovery](#deferred-graph-discovery-experimental) |
| Functions that built-in kinds export | [Helpers from built-in kinds](#helpers-from-built-in-kinds) |
| Kinds that run tests or analyzers | [Script-backed Test Target Kinds](#script-backed-test-target-kinds), [Lint Target Kinds](#lint-target-kinds) |
| Tools and libraries from the operating system | [System dependencies](#system-dependencies) |
| Helpers for writing `loop` targets | [Loops](#loops) |

The installed version can print its own contract, with complete starters for a
build, a test and a lint kind:

```sh
struo query module-contract --format json
```

## Loading Project Modules

List module files in the root manifest:

```starlark
modules(paths = ["modules/*.star"])
```

When the workspace root is a `struo.star`, you don't need this entry for a file
that a package's `struo.star` loads, directly or through other loaded files. Such
a file is a project module when it exports a target kind. Files that only define
macros are evaluated where they are loaded and are not project modules.

Each file exports one or more target kinds as public symbols, which are module
globals that do not start with `_`. The symbol's name becomes the kind's name
unless the kind sets `kind`:

```starlark
def _copy_impl(ctx):
    out = declare_output("copied.txt")
    srcs = glob(ctx["srcs"])
    copy_path(
        srcs[0],
        out,
        inputs = srcs,
        identifier = ctx["label"]["id"] + ":copy",
    )
    return {
        "label_id": ctx["label"]["id"],
        "copied_file": out,
    }

copy_generated = target_kind(
    docs = "Copy one declared source file into the target output directory.",
    attrs = [],
    providers = ["copied_file"],
    verbs = [verb("build", ["default"])],
    impl = _copy_impl,
)
```

A project kind cannot reuse the name of a built-in kind.

Module globals cannot change once a module has loaded. A resolver or
implementation that assigns into a module-level list or dictionary fails with
`Immutable`. Keep state in local values. Calling a host global again is cheap,
because Struo remembers the answer to a repeated question.

Check a module without running anything:

```sh
struo query validate-module modules/copy.star --format json
```

### Helpers every module can call

These functions are always available, without a `load`:

| Helper | Returns |
| --- | --- |
| `_configured_attr(ctx, name, default, extra_tokens = [])` | One attribute with `select` and `concat` resolved, or `default` when it is unset |
| `_configured_attrs(ctx, extra_tokens = [])` | Every attribute, resolved the same way |
| `_transitive_list(value)` | The items of a field that holds a list, a transitive set or `None` |
| `_test_output_dir(ctx)` | The directory for this test run's files, separate for each batch |
| `_portable_test_configuration(ctx, tool_attributes, tool_identity, env)` | The record described in [Portable test runs](#portable-test-runs) |
| `_glob_literal(path)` | A glob that matches `path` itself, with `[`, `]`, `*` and `?` escaped |
| `_action_source_files(paths)` | A value for `source_files`; see [Name and describe actions](#name-and-describe-actions) |
| `_action_metadata`, `_action_package`, `_action_platform`, `_action_context` | Parts of a `presentation` record |
| `_linkopt_groups`, `_dep_linkopt_groups`, `_linkopts_of_groups` | Link options grouped by library; see [Transitive Sets](#transitive-sets) |

Public functions and target kinds that built-in kinds export are available too.
Naming one in your code, outside a comment or string, loads it and everything it
needs. [Helpers from built-in kinds](#helpers-from-built-in-kinds) lists the
functions.

## Target Kind Schema

`target_kind(...)` declares what `struo query schema` and the
[Model Context Protocol](https://modelcontextprotocol.io/) tools report about a
kind. `rule(...)` is another name for it and takes the same options.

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
| `source_references` | list | `[]` | [`source_reference(...)`](#external-rule-assimilation) declarations |
| `impl` | function | `None` | Takes [`ctx`](#implementation-context), declares actions and returns a dictionary of provider fields |
| `resolver` | function | `None` | Takes a [restricted `ctx`](#dependency-resolver-contract) and returns more targets while the graph loads |
| `resolver_metadata_only` | bool | `False` | The resolver only returns `attrs`; see [below](#a-resolver-that-only-returns-attributes) |
| `lock` | string | `None` | Directory name under `struo.lock` for the pins of this kind's resolver, such as `"crates"`; see [below](#pin-dependencies-with-struo-lock) |
| `lock_per_target` | bool | `False` | Give each target its own pin file, so several can share a directory. Needs `lock` |
| `lock_name_fold` | string | `None` | For `lock --update`, lowercase ASCII package names and replace each run of these separators with the first separator. Needs `lock`. By default names match exactly |
| `accepts_ready_dependencies` | bool | `False` | Start before dependencies have finished; see [below](#start-before-dependencies-finish) |

Modules written before `verb` existed keep working: `capabilities`,
`capability(...)`, `enables_capability`, `default_capability` and
`ctx["capability"]` mean the same as `verbs`, `verb(...)`, `enables_verb`,
`default_verb` and `ctx["verb"]`.

### Attributes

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

A wrong value is reported before analysis, names the attribute and suggests a
repair.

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

### Dependency roles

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

### Verbs

`verb(name, output_groups, requires_outputs = [])` declares a command the kind
supports.

- `name` is the command, such as `build`, `lint`, `run`, `test`, `artifact`,
  `metadata`, `test-discovery` or `affected-inputs`.
- `output_groups` names the groups of outputs the command offers.
- `requires_outputs` names output groups that must be built first.

### Start before dependencies finish

Set `accepts_ready_dependencies = True` only when the implementation reads
dependency fields as descriptions, and never opens or probes the files they name.
Struo may then analyze the target before a dependency finishes. Declare every
generated file in the `inputs` of the action that reads it, including actions
declared by a [planner](#deferred-action-planning). Struo waits for those files
before it runs the action.

The dependency can offer files early in two ways:

- [`ready_outputs`](#release-an-output-early) on `run_action`, for a file that is
  complete while its command still runs.
- The provider field `action_completion_outputs`, a list of declared output paths
  that consumers may read as soon as the action that writes them finishes, without
  waiting for the target's other actions.

`action_completion_outputs` works for outputs of command and file-write actions
that are not `intermediate`. A path that overlaps another action's outputs,
argument files, writes or cleanup waits for the whole target, and so does every
path of a target that uses `expand_actions`. If the dependency fails later, the
build still fails.

### A resolver that only returns attributes

With `resolver_metadata_only = True`, the resolver returns only `attrs`.
`ctx["files"]` is empty, because Struo does not read `srcs` or `resolver_inputs`
for it. It cannot add targets, dependencies or deferred work, and it does not
claim nested native projects.

A resolver or a deferred callback can emit targets of such a kind. The code that
emits one must supply its attributes, because its resolver does not run.

## Generated Sources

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

## Tool Requirements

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

## Starter Examples

`example(...)` points at a small workspace that people and agents can copy. The
example is a real directory with its manifest and sources.

| Option | Default | Meaning |
| --- | --- | --- |
| `slug` | | Identifier |
| `name` | | Title |
| `use_when` | | When to choose this example |
| `path` | `examples/<slug>` | Directory, relative to the module's package and inside it |
| `platforms` | `[]` | Platforms the example runs on |
| `entrypoint` | `None` | The kind of the target the example declares, when the advertised kind only appears after a build expands a [deferred graph](#deferred-graph-discovery-experimental), or during a `struo run` for an event |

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

## External Rule Assimilation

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

## Implementation Context

The implementation receives `ctx`, a dictionary:

| Field | Value |
| --- | --- |
| `ctx["label"]` | `package`, `name` and `id`, the target's stable identifier |
| `ctx["attr"]` | Attributes from the manifest, with `select` and `concat` unresolved |
| `ctx["srcs"]` | Source patterns, followed by the `files` of [`srcs` dependencies](#generated-sources) |
| `ctx["deps"]` | Provider fields of each target in `deps` |
| `ctx["deps_by_role"]` | The same, grouped by role. Its `deps` entry is `ctx["deps"]` |
| `ctx["build_dir"]` | Workspace-relative directory for the target's outputs |
| `ctx["scratch_dir"]` | Workspace-relative directory for helper files that are not outputs |
| `ctx["verb"]` | The command being analyzed, such as `build` |
| `ctx["configuration"]` | `os`, `arch` and `tokens` of the target platform, with tokens in the order `select` tries them |
| `ctx["execution"]` | Where commands will run, or `None`; see [below](#selected-execution-context) |
| `ctx["run"]["visible"]` | True when `struo run --visible` was used |
| `ctx["run"]["args"]` | Arguments after `--` in `struo run`, and `[]` for other commands |
| `ctx["test"]["filters"]` | Identifiers of the tests to run, or `[]` for all |
| `ctx["test"]["batch_id"]` | Identifier of the batch when Struo splits a test target, or `None` |

The implementation returns a dictionary of [provider fields](#providers). Read
fields from `ctx["deps"]` and `ctx["deps_by_role"]`, and do not branch on a
dependency's name or kind.

Each dependency gives you your own copy of its lists and dictionaries, so changing
one does not affect another target. Within one call, `ctx["deps"]` and
`ctx["deps_by_role"]["deps"]` are the same objects.

### Selected execution context

`ctx["execution"]` and the global `execution_context()` return the same dictionary
when an infrastructure provider runs the commands, and `None` otherwise.
`execution_context()` also returns `None` while a schema loads. Resolvers, deferred
callbacks and planners can read both.

| Key | Present |
| --- | --- |
| `provider` | Always |
| `executor`, `environment`, `account`, `project` | When configured |
| `properties` | When not empty. Data from the `properties` of `use_infrastructure(execution = ...)` that your kind reads and checks |

If you select a provider for one command, it receives the properties only when it
is the configured execution provider. The values are part of each action's cache
key.

For [Apple builds on Linux](/guide/graph/apple/linux#send-a-workspace-sdk-through-the-cache),
`properties.apple.workspace_sdk` declares a workspace-relative Swift SDK bundle
as an input to compilation, linking, archiving and signing. It replaces the
worker's `developer_dir`, `tools` and `sdks` settings. The entire directory goes
to the remote cache. Only use a bundle you may share with the provider.

`host_os()`, `host_arch()` and the other `host_*` functions still describe the
computer that runs Struo. `execution_platform()` returns the machine that runs the
commands, such as `{"os": "linux", "arch": "x86_64"}` in the same spelling. It is
`None` when nothing says what that machine is, and the project can then set
`OSFamily` and `Arch` in the `platform` property. When commands run elsewhere, take
tool paths from the properties.

### Report a failure

To report an error with a repair, call `fail` with `struo.diagnostic.v1 ` followed
by one JSON object:

```starlark
fail("struo.diagnostic.v1 " + json_encode({
    "code": "stamp_text_empty",
    "message": ctx["label"]["id"] + ": `text` is empty",
    "attribute": "text",
    "repairs": ["Set `text` to the line to write."],
}))
```

`code` and `message` are required. Struo adds the target. Any other text is
reported as a general analysis failure.

An error with this form from a resolver stays with its target, so unrelated
targets still load. Building that target, or one that depends on it, reports the
error. Any other resolver failure stops graph loading.

## Actions

An action is one command, with the files it reads and writes and the settings that
affect it. Struo builds the cache key from what you declare: arguments, argument
files, environment, working directory, setup paths, tool identity, input contents
and, by default, the target's earlier actions. Editing a module without changing
what an action declares keeps its results.

The key of a command also holds the operating system and architecture of the computer
that runs it, so an arm64 computer never reuses a command's result from an x86-64 one.
For remote execution, the provider's settings are in the key instead. Downloads and file
actions, such as `write_path` and `copy_path`, are shared between all computers.

If a source changes while a command runs, the build uses the result but doesn't cache it.
The next build runs the command again. On macOS and Linux this also covers a change that
is undone before the command ends. The same happens when the command itself writes to a source input or creates a hard
link to it. To keep such a command cached, copy the file first and work on the copy.
If the command has to change the input in place, name it in `rewritten_inputs`.

Struo can't tell the command's own change to a rewritten input from an edit you save
at the same moment, so list only what the command changes. A directory in the list
doesn't cover the files below it that `inputs` also names. A cache hit doesn't repeat
the change unless the file is restored in another way. The option can't be combined with
`local_state`.

Struo can't notice a file that appears while a command runs if the inputs come from
`glob()`. When a command reads everything in a directory, declare the directory as the
input.

### Outputs and paths

Declare only outputs the command will write. For example,
[`rust_binary`](/reference/prelude/rust_binary) requires the default Windows
symbol file only when `msvc_pdb = True`. A build script can redirect that file
even when the compiler flags request debug information.

| Function | Returns |
| --- | --- |
| `declare_output(name)` | A path in the target's build directory, reserved for an output |
| `execution_env(name)` | The `PATH` or `HOME` of whoever runs the command, for `env` in `run_action`. The cache key doesn't contain the value, so computers where it differs share results. Compare what matters in another way, such as a tool's version |
| `execution_path(path)` | The absolute path of a workspace-relative path, wherever the command runs. Use it in `argv` and `env` for tools that need an absolute path, so the cache key does not contain your checkout's location |
| `portable_tool_path(path)` | The path of a tool on this computer, or a search path, with your home directory replaced by a placeholder that Struo fills in when the command runs. Use it in `argv`, `env` and `toolchain_identity` so people with different home directories share results. The key must identify the tool in another way, such as by version or `host_file_sha256` |
| `private_path(path)` | A path in the private scratch directory of a [read-only command](#read-only-commands). `""` is the directory itself |
| `private_empty_file()` | An empty file, new for each read-only command |
| `execution_tool(path, resolve, suffix = "")` | A tool on this computer, tied to the same tool on a prepared worker |

`execution_tool` keeps `path` for local runs. On a prepared worker, Struo runs the
argument list `resolve`, which must print one absolute path, appends the relative
`suffix`, and checks that the executable there has the same SHA-256 as `path`. A
missing or different tool fails the action. Use the value in `argv` and `env`, not
in generated files or response files.

Declare every file an action reads. Naming a path in `argv` or `env` does not make
it an input. When one action copies files into a directory that another action
wrote, declare that directory as an input of the copy.

### Run a command

```starlark
run_action(
    argv = [compiler, "-c", "src/main.c", "-o", object_file],
    inputs = ["src/main.c", "include/api.h"],
    outputs = [object_file],
    identifier = "compile-main",
    display_name = "Compile main.c",
    source_files = ["src/main.c"],
)
```

The basic options of `run_action`:

| Option | Default | Meaning |
| --- | --- | --- |
| `argv` | | Command and arguments: strings or [`cmd_args`](#build-long-command-lines) values |
| `inputs` | `[]` | Files and directories the command reads: a transitive set, or a list of strings and sets |
| `outputs` | `[]` | Paths the command must write. Struo creates their parent directories |
| `cwd` | workspace root | Workspace-relative working directory |
| `env` | `{}` | Environment variables, as strings |
| `inherit_parent_env` | `False` | Also pass your shell's environment. Explicit `env` values win. Needs `sandbox = "off"` |
| `secrets`, `secret_caching` | `None` | See [Secrets in actions](#secrets-in-actions) |
| `stdout`, `stderr` | `None` | Output files that receive the stream |
| `clean_paths` | `[]` | Paths to remove before the command runs |
| `create_dirs` | `[]` | Directories to create before the command runs |
| `success_exit_codes` | `[0]` | Exit codes that mean the outputs are valid. Must not be empty |
| `timeout_ms` | `None` | Deadline in milliseconds, a positive integer. Waiting for a free slot does not count |
| `sandbox` | `"off"` | See [Sandboxes and network access](#sandboxes-and-network-access) |
| `network` | `"unrestricted"` | `"deny"` blocks network access |
| `machine` | `None` | See [Share a machine between commands](#share-a-machine-between-commands) |
| `identifier` | `None` | Stable name for logs and errors |

Options that control caching and scheduling:

| Option | Default | Meaning |
| --- | --- | --- |
| `cacheable` | `True` | Reuse the result. Set `False` for commands with side effects. An uncached command can run a second time in one build when the cache has lost a result the build needs, so put commands that must run only once in a `run` verb |
| `toolchain_identity` | `None` | Text added to the cache key, such as a tool's version |
| `depends_on_prior_actions` | `True` | Run after the target's earlier actions and include them in the cache key. With `False`, `inputs` and `outputs` decide the order |
| `resources` | one CPU slot, 250 MiB | Estimated use; see [Reserve memory and CPU](#reserve-memory-and-cpu) |
| `intermediate` | `False` | Only later actions of this target read the outputs. On a cache hit they stay in the cache until an action needs them |
| `read_only_outputs` | `False` | Nothing writes into the outputs later, so Struo may hard link identical files of 64 KiB or more to save disk space. Not part of the cache key |
| `input_discovery` | `None` | See [Let the compiler report its inputs](#let-the-compiler-report-its-inputs) |
| `ready_outputs` | `None` | See [Release an output early](#release-an-output-early) |
| `local_state` | `None` | See [Local execution state](#local-execution-state) |
| `local_args` | `[]` | Arguments that make the command use `local_state`. See [Share results before using state](#share-results-before-using-state) |
| `rewritten_inputs` | `[]` | Entries of `inputs` that the command itself changes. See [Actions](#actions) |
| `track_reads`, `untracked_entries` | `False`, `[]` | See [Read-only commands](#read-only-commands) |
| `private_artifact_outputs` | `False` | See [Deferred Action Planning](#deferred-action-planning) |
| `requires_toolchain`, `relocatable`, `normalize_roots` | `None`, `False`, `[]` | See [Toolchains with committed facts](#toolchains-with-committed-facts) |
| `display_name`, `source_files`, `presentation`, `history` | `None` | See [Name and describe actions](#name-and-describe-actions) |

Details that change what you should write:

- A symbolic link in `inputs`, or inside a directory listed there, counts with the
  file it leads to, so an edit to that file runs the command again. A link to a
  directory in the workspace does not: list the files the command reads there too.
  The same goes for a link to a file in `.struo`.
- With `depends_on_prior_actions = False`, list every generated file the command
  reads in `inputs`. Consecutive actions like this run at the same time when their
  paths do not conflict. Uncached actions run one at a time.
- Setup with `clean_paths` and `create_dirs` runs only when the command runs, not
  on a cache hit. In a sandbox it affects the staged copy. Some infrastructure
  providers reject `create_dirs`.
- If `success_exit_codes` leaves out `0`, a command that exits with `0` fails.
- A cacheable action with `inherit_parent_env = True` puts the whole environment
  in its cache key, so any changed variable runs it again.
- `timeout_ms` ends the command and its child processes. A process that detached
  itself is not stopped.
- When two actions write the same place, a later directory output replaces earlier
  files below it, and a later file replaces the one in an earlier directory.
- An uncached command that runs directly in the workspace, with
  `sandbox = "off"` and network access, does not save the contents of directory
  and symbolic link outputs. The same is true of an uncached local command with
  `intermediate = True`. Leave those outputs unchanged until their readers finish.
  Actions that read them always run. If such an output is needed again after it was
  removed, the build stops. Make the action cacheable, or use an input sandbox
  without `intermediate`, when readers need to restore it.

### Reserve memory and CPU

Struo starts an action when its estimate fits the memory and CPU budget. Raise the
estimate for heavy commands:

```starlark
resources = {
    "cpu_slots": 1,
    "memory_bytes": 2 * 1024 * 1024 * 1024,
    "slots": {"device": 1},
}
```

| Key | Value |
| --- | --- |
| `cpu_slots` | Positive integer. Default 1 |
| `memory_bytes` | Nonnegative integer. `0` means the default estimate, normally 250 MiB |
| `slots` | Names mapped to nonnegative counts. A count of `0` removes the entry |

A named slot stands for something on the computer that one action uses at a time,
such as a device. Two actions that name the same slot never run together, even in
separate Struo processes of the same user. Unknown keys and values of another type
fail analysis.

These are estimates, not limits on the process. Struo lowers a request that exceeds
the whole budget. An infrastructure provider may use them to choose the size of a
worker.

### Sandboxes and network access

| `sandbox` | The command sees |
| --- | --- |
| `"off"` | The workspace |
| `"inputs"` | A private directory with only the declared inputs. Outputs move back after success |
| `"copied-inputs"` | The same, with real copies for tools that cannot follow symbolic links |
| `"read-only-workspace"` | The whole computer read-only, with a private writable directory |

| `network` | Allows |
| --- | --- |
| `"unrestricted"` | Everything |
| `"deny"` | No network sockets, including loopback. Local Unix sockets still work |
| `"bind-only"` | Creating and binding a socket, without connecting or listening. Only with `"read-only-workspace"` |

A computer or infrastructure provider that cannot block the network refuses the
action.

Declare every file a command reads. When a dependency comes from the cache, its
outputs stay there until something needs them. Before a command runs, Struo
restores the inputs it declares, and every output of a dependency at or under a
`.struo/out/` path in `argv`, an argument file or `env`. So a compiler that gets
`-I` with a dependency's directory finds the headers in it, even the ones the
action forgot. Struo can't see a path that is only written inside another file, and
an undeclared file never changes the cache key.

To find undeclared files, run `struo query validate-actions`. It runs the actions
without the cache and reports paths they create, change or delete without
declaring them. On Linux (x86-64 and arm64) and macOS it also reports workspace
files they read without declaring them.

### Read-only commands

Use `sandbox = "read-only-workspace"` to run a program you do not control, such as
an executable manifest, without letting it write to the project:

```starlark
run_action(
    argv = [tool, "describe", "--out", private_path(out)],
    env = {"TOOL_HOME": private_path("home")},
    outputs = [out],
    cacheable = False,
    network = "deny",
    sandbox = "read-only-workspace",
)
```

The action must run locally and must have:

- `cacheable = False` unless caching deterministic stdout as described below,
  and `network` set to `"deny"` or `"bind-only"`
- outputs under `.struo/out/`
- no `inherit_parent_env`, `clean_paths`, `create_dirs`, `intermediate` or
  argument files
- `stdout` and `stderr`, when set, as separate declared outputs that do not
  overlap another output

Struo keeps deterministic stdout captures in the local cache for this checkout only.
To opt in, explicitly set `cacheable = True`, set
`network = "deny"`, supply nonempty `inputs` and `toolchain_identity`, and
declare `stdout` as the only output. Leave `track_reads` off, omit `local_state`
and leave `rewritten_inputs` empty. The sandbox still allows reads outside the inputs. Opt in only when the
inputs, command, toolchain and environment fully determine the result and cache
readers may see it. Declare these captures during target analysis, outside
`expand_actions`. Local caching applies to the capture itself. A `defer_graph`
callback that copies the text into another target can publish it through that
target's outputs. Never capture secrets this way.

Pass `private_path(output)` so the command writes where Struo collects the output.
`TMPDIR`, `TMP` and `TEMP` name the private directory, and `HOME` does too unless
you set it. Paths that start with `.struo-` inside it are reserved. No other
environment variables are inherited.

Struo publishes the outputs after an accepted exit code. Files must be regular,
without hard links, with mode 0644 or 0755. Directories must have mode 0755.
Symbolic links and special files fail the action.

Linux needs bubblewrap, Landlock and seccomp. On Ubuntu with restricted user
namespaces, also load the packaged `bwrap-userns-restrict` AppArmor profile. macOS
uses its built-in sandbox. When the protection is missing, the action fails. Tools
that delegate work to another service fail too.

With `track_reads = True`, Struo records every path the command read, looked for,
listed or ran, including paths that did not exist. A later query checks those paths
instead of running the command, so the result can be used by read-only queries.
This works on Linux (x86-64 and arm64). Elsewhere the action runs as usual, and
its result cannot be used that way. `untracked_entries` lists plain entry names,
such as `["_build"]`, to leave out of recorded directory listings.
If a file changes while a command reads it, read-only queries can't use that result, and
the next build runs the command again.

### Share a machine between commands

`machine` runs a command in a small virtual machine that stays up for later
commands. Files, installed packages and background processes that one command
leaves there are available to the next one.

```starlark
run_action(
    argv = ["sh", "-c", "apt-get update && apt-get install -y jq"],
    machine = {"name": "checks", "image": "ubuntu:24.04", "disk_mib": 20480},
    resources = {"cpu_slots": 4, "memory_bytes": 8 * 1024 * 1024 * 1024},
    timeout_ms = 10 * 60 * 1000,
    cacheable = False,
)
run_action(
    argv = ["sh", "-c", "jq .version package.json > version.txt"],
    inputs = ["package.json"],
    outputs = ["version.txt"],
    machine = {"name": "checks", "stop": True},
    cacheable = False,
)
```

| Field | Meaning |
| --- | --- |
| `name` | Names the machine within one build |
| `image` | Start the machine from this container image before the command. Leave it out to use a machine that is already running |
| `disk_mib` | Size of the writable disk, on the command that sets `image` |
| `user` | The user inside the machine that runs the command. Defaults to the image's user. It can write to the directories the `outputs` go in |
| `stop` | Stop and remove the machine after the command |

- The machine keeps the `resources` of the command that starts it until it stops.
  Later commands use that reservation, so their own `resources` have no effect.
  Struo reduces its memory to what fits, and keeps 1.25 GiB of the memory limit free
  for the work between commands.
- Commands on one machine run one at a time. When they belong to different targets,
  each target must depend on the one before it.
- Struo copies `inputs` into the machine before the command and `outputs` back after
  it. Commands start in the machine's copy of the workspace.
- Such a command needs `cacheable = False`, because its result depends on what
  earlier commands left behind. It cannot use secrets, a sandbox, argument files,
  `stdout`, `stderr`, `clean_paths` or `create_dirs`.
- A command that fails or times out also stops its machine. Struo stops any machine
  that is still running when the build ends, also when Struo itself is killed.
  The machine is switched off without a shutdown, and its disk is deleted.
- Machines run on this computer, also when other actions use an infrastructure
  provider. They need hardware virtualization on Linux, or a Mac with Apple silicon.

### Let the compiler report its inputs

Compilers often write a dependency file that lists what they read.
`input_discovery` uses it to avoid runs for files that do not matter:

| Key | Meaning |
| --- | --- |
| `depfile` | Path the command writes, in Make syntax. Struo removes it before the run and does not cache it |
| `record` | Path where Struo writes what the command read. It is cached with the action, and must not be in `outputs` |
| `candidates` | Files from `inputs` that the command may or may not read, such as a whole directory |

The candidates leave the cache key. Struo reuses a result while every file the
command reported has the same content, and keeps the last eight results. If the
command writes no dependency file, all candidates count as read. That includes files
outside the workspace: one in your home directory is compared with the file at the
same place in the home directory of whoever reuses the result. Files under `.struo/`
and directories that contain the workspace are not recorded.

If a file the command read changes before the command ends, the build finishes but
Struo doesn't cache the result, so the next build runs the command again.

This applies to local actions without a sandbox. Otherwise every input stays in
the cache key. `struo query affected-tests` looks at declared inputs only, so
declare each file that should select tests.

### Release an output early

`ready_outputs` lists files that other targets may read while the command still
runs. The command announces each file with one line of JSON:

```starlark
run_action(
    argv = argv,
    outputs = [metadata, library],
    ready_outputs = [{
        "path": metadata,
        "stream": "stderr",
        "event": {"artifact": "metadata"},
        "rendered_field": "rendered",
    }],
)
```

| Key | Meaning |
| --- | --- |
| `path` | A declared output. It must be a regular file that nothing changes after the announcement |
| `stream` | `"stdout"` or `"stderr"`. The stream cannot be redirected |
| `event` | Nonempty string map. A line announces the file when all these fields match |
| `rendered_field` | Optional. For JSON lines on this stream, show this string field and hide objects without it |

Lines over 64 KiB and malformed JSON are ignored. Without an announcement,
readers wait for the command. The path cannot belong to an `intermediate` action or
overlap another action's writes, and the target cannot use `expand_actions`.

Early release works for cacheable local commands with `sandbox = "off"`. Readers
must set [`accepts_ready_dependencies`](#start-before-dependencies-finish). If the
command later fails, or the file changed, the build fails.

### Build long command lines

`cmd_args(args, use_arg_file = None, format = None, before_each = None)` builds
part of a command line from strings and transitive sets without copying them:

```starlark
argv = [
    compiler,
    cmd_args(include_dirs, before_each = "-I"),
    cmd_args(defines, format = "-D{}"),
    cmd_args(sources, use_arg_file = {"path": ctx["scratch_dir"] + "/sources.txt"}),
]
```

| Option | Meaning |
| --- | --- |
| `format` | Rewrites each item. Must contain one `{}` |
| `before_each` | A separate argument before each item |
| `use_arg_file` | Write the arguments to a file and pass that file. Takes `path`, and optionally `format` and `arg_format` |

Inside `use_arg_file`, `format` supports `line-delimited`, which writes one
argument per line without escaping and rejects arguments that contain a newline.
`arg_format` defaults to `@{}`. Use `ctx["scratch_dir"]` for the file, or
`declare_output` when it is also an output. Order, duplicates and empty arguments
are kept.

### Name and describe actions

These options change what people see, never the cache key. `run_action` and the
file actions below accept `display_name`, `source_files` and `presentation`,
except `extract_zip` and `merge_test_coverage`. `expand_actions` accepts only
`presentation`.

| Option | Meaning |
| --- | --- |
| `display_name` | Name such as `Compile main.c`. Do not include secrets, arguments or absolute paths |
| `source_files` | Repository-relative files to link from the action. Use `/` separators, without `.` or `..` segments |
| `presentation` | The package, platforms and context the action belongs to |
| `history` | A key that identifies the same step across runs. `run_action` only |

`_action_source_files(paths)` turns workspace paths into a `source_files` value. It
leaves out directories, generated files and files outside the workspace, and makes
paths relative to the Git checkout, or to `GIT_WORK_TREE` when it is set.

```starlark
presentation = _action_metadata(
    package = _action_package("custom", "library", version = "1.2", origin = "registry"),
    platforms = [_action_platform("custom", "native-target", label = "Target platform")],
    context = [_action_context("custom.mode", "release", label = "Release")],
)
```

| Record | Fields |
| --- | --- |
| `package` | `ecosystem`, `name`, `version`, `revision`, `digest`, `origin` |
| `platforms` | `scheme`, `id`, `label`, and `usage`, which is `product` or `build-tool` |
| `context` | `key`, `value`, `label` |

All fields are optional. A platform describes what the action builds for, not where
it runs. Never put environment values, credentials, URLs with credentials or
absolute paths in these records.

An action keeps at most eight platforms and eight context entries, with 2048 bytes
of text in total. Names and labels hold 128 bytes, and identifiers, versions and
values 256 bytes. `ecosystem`, `origin`, `scheme`, `usage` and `key` hold 64 ASCII
letters, digits, `.`, `_` or `-`. Invalid or longer entries are left out, and the
action still runs. `expand_actions(..., presentation = ...)`
passes platforms and context to the actions it declares, but not the package.

`action_history_key(namespace, components)` returns a value for `history`.
`namespace` is 1 to 64 ASCII bytes and should carry a version, such as
`acme.compile.v1`. `components` is 1 to 8 strings, 2048 bytes in total, without
control characters. Use the target, the step and the output variant. Do not use run
identifiers, positions, digests, revisions, labels, absolute paths or credentials.
An invalid key is ignored. Actions that a planner declares need their own keys.

### File actions

These work on every platform without a shell. Paths are workspace-relative. Each
source is an input automatically, and `inputs` adds other paths that affect the
result. Where the signature shows them, `identifier` names the action and
`cacheable` defaults to `True`.

| Function | Effect |
| --- | --- |
| `write_path(path, content)` | Write a string or a list of byte values |
| `copy_path(source, destination, kind = "file", inputs = [], toolchain_identity = None, identifier = None, cacheable = True, strip_prefix = None, exclude_names = [])` | Copy files; see the kinds below |
| `link_path(source, destination, identifier = None)` | Create a relative link to an existing path. Never cached. Windows needs permission to create links |
| `prepare_path(path, kind, identifier = None)` | `"remove"` a path, create a `"directory"`, or `"unlink"` an entry that is not a directory. Never cached. `"unlink"` works on Linux and Apple systems and follows no symbolic link in the workspace path |
| `write_tree_digest(root, output, include_suffixes = [], inputs = [], identifier = None, cacheable = True)` | Write a list of the files in a directory with their digests. A missing directory gives an empty file |
| `materialize_host_file(source, destination)` | Copy one file from an absolute path on this computer, with its permissions |
| `materialize_host_tree(source, destination)` | Copy a directory from an absolute path on this computer |

`copy_path` has four kinds:

| `kind` | Copies |
| --- | --- |
| `"file"` | One path. A link to a directory becomes a real directory |
| `"executable_file"` | One file, marked executable |
| `"tree"` | Files and directory contents, replacing the destination and keeping links as links. `[]` makes an empty directory |
| `"files"` | A list of files into a directory, each at its path below `strip_prefix`. A file outside `strip_prefix` fails analysis. The outputs are the files, so several copies can fill one directory |

```starlark
copy_path(["web/a.css", "web/js/b.js"], out_dir, kind = "files", strip_prefix = "web")
copy_path("vendor/Kit.framework", bundle, kind = "tree", exclude_names = ["Headers", "*.tbd"])
```

Prefer one `"files"` copy over many single copies, because every action has its own
cache lookup. `exclude_names` applies to `"tree"` and skips matching entries at any
depth, with everything below them. A pattern is a name or `*suffix`, without `/`. A
source you pass directly is always copied. A `"tree"` destination cannot be the
workspace root, and its parent cannot pass through a link. Declaring the same copy
twice in one target has no effect, so helpers can repeat it.

Both `materialize_host_*` functions record the content during analysis and check it
again when they run. In a directory, a link to a file outside it is copied as that
file, and a link to a directory outside it fails analysis.

### Archives

`write_archive(entries, output, sha256_output = None, format = "tar", inputs = [], identifier = None, cacheable = True, uncompressed_sha256_output = None)`
writes an archive whose bytes depend only on its entries:

```starlark
write_archive(
    [
        {"kind": "file", "source": binary, "path": "bin/tool", "mode": 493},
        {"kind": "symlink", "target": "tool", "path": "bin/tool-latest"},
    ],
    archive,
    format = "tar.gz",
)
```

| Entry key | Default | Meaning |
| --- | --- | --- |
| `kind` | | `"file"`, `"directory"`, `"tree"` or `"symlink"` |
| `path` | | Path in the archive |
| `source` | | File or directory to add. Only for `"file"` and `"tree"`, and required there |
| `target` | | Where the link points. Only for `"symlink"`, and required there |
| `mode` | 420 (0644), or 493 (0755) for a directory | Permission bits, at most 4095 |
| `directory_mode` | 493 (0755) | Permission bits of directories in a tree |
| `owner_id`, `group_id`, `mtime` | `0` | Numeric owner, group and modification time |

`format` is `"tar"`, `"tar.gz"` or `"zip"`. `sha256_output` receives the digest of
the archive. `uncompressed_sha256_output` receives the digest of the tar inside a
`"tar.gz"`, and other formats reject it. A zip has fixed timestamps and does not
store owners. Outputs cannot overlap a source or each other, or be symbolic links.

| Function | Extracts |
| --- | --- |
| `extract_archive(*, source, destination, format, strip_components = 0, identifier = None)` | A workspace archive in any format `download` accepts, including one that an earlier action wrote |
| `extract_zip(source, destination)` | A workspace zip file |

The source is an input, and the destination is replaced. The two cannot overlap or
be symbolic links. A bad archive leaves an existing destination as it was. The
size rules of [`download`](#downloads) apply, based on the size of the file.

### Downloads

`download(*, urls, destination, integrity, extract = None, strip_components = 0, executables = [], request_headers = {}, authorization_env = None, memory_bytes = None, identifier = None)`
fetches content whose digest you know:

```starlark
download(
    urls = ["https://example.com/tool-1.2.0.tar.gz"],
    destination = declare_output("tool"),
    integrity = {"sha256": tool_sha256},
    extract = "tar.gz",
    strip_components = 1,
)
```

| Option | Meaning |
| --- | --- |
| `urls` | `http://`, `https://` or absolute `file://` addresses, tried in order until one serves the right bytes |
| `integrity` | A string such as `"sha512-<base64>"`, or one entry such as `{"sha256": "<hex>"}`. Supports `sha1`, `sha256`, `sha384` and `sha512`. Two different values for the strongest algorithm are rejected |
| `extract` | `None` keeps the file. `"zip"`, `"tar"`, `"tar.gz"`, `"tar.xz"`, `"tar.zst"`, `"nar.xz"` or `"nar"` writes a directory |
| `strip_components` | Leading path segments to drop from each entry |
| `executables` | Files below the destination to make executable. A missing one fails. Without `extract`, its one entry names the downloaded file, and the destination becomes a directory |
| `request_headers` | Extra headers with lowercase names. Never put a secret here |
| `authorization_env` | Name of an environment variable that holds the whole `Authorization` header, or a scheme and a name, such as `Bearer API_TOKEN`, when the variable holds only the credential. Struo reads it when the action runs and never stores it |
| `memory_bytes` | Memory to reserve. It decides how many downloads run at once, and an archive's entry list may use a quarter of it |

The cache key holds the integrity, extraction, `executables` and destination, not the
addresses, headers or credentials. Tar extraction skips hard links, keeps symbolic links that stay inside
the destination, and sets modes to 0755 or 0644. Tar paths and link targets hold at
most 4096 bytes. Nar extraction needs a Unix system, a directory at the root of
the archive and `strip_components = 0`. With `"nar"`, `integrity` is that of the
uncompressed archive, and a mirror may serve it as xz, zstd or uncompressed.

By default, an archive may hold at most 4 GiB and one million entries. Its files may expand to
at most 4 GiB, or 64 times the download size if that is smaller. A download fails
after 30 seconds without progress, or after 30 minutes. Zip files with several
disks, extra leading or trailing data or inconsistent records are refused.

| Shorthand | Same as |
| --- | --- |
| `download_file(url, sha256, destination, authorization_env = None, identifier = None, cacheable = True)` | `download` with one address and no extraction |
| `download_and_extract(url, sha256, destination, authorization_env = None, identifier = None, cacheable = True)` | `download` with one address and `extract = "zip"` |

### Get source from Git

`git_acquire(*, url, revision, destination, submodules, omit_absolute_links = False, cache_only = False, identifier = None)`
writes the files of one commit, without Git metadata:

| Option | Meaning |
| --- | --- |
| `url` | Anonymous HTTPS, or an absolute `file://` address in canonical form. No credentials, query or fragment |
| `revision` | Full commit ID of 40 or 64 hexadecimal characters. Branches and tags are not accepted |
| `submodules` | Required: `"reject"`, `"omit"` or `"recursive"` |
| `omit_absolute_links` | `True` leaves out links to absolute paths, such as those of a root filesystem kept in a submodule, and directories that hold nothing else |
| `cache_only` | `True` fails instead of contacting the origin when the result is not cached. Not part of the cache key |

With `"recursive"`, each submodule is fetched at the commit its parent records, and
relative addresses resolve against the parent. An HTTPS repository cannot refer to
local files. A missing or ambiguous submodule entry fails.

Your Git configuration and credential helpers are not used. Executable bits and
links that stay inside the tree are kept, and other links that leave it fail. Local
repositories that store their objects elsewhere are not supported. The destination
cannot overlap the source or pass through a symbolic link.

Git paths can contain UTF-8 names. Struo keeps their original spelling and rejects
paths that collide after Unicode normalization or case folding. The same check
prevents a symbolic link from reaching another link through a different spelling.
On Linux and macOS, Struo keeps literal `?` characters in Git paths. On Windows,
Struo reports the unsupported path and stops rather than renaming or skipping it.

### Look up changing data

`fetch_response(...)` fetches something that can change, such as a package index,
and keeps the answer until you ask for a new one:

```starlark
fetch_response(
    url = "https://registry.example.com/left-pad",
    destination = declare_output("left-pad"),
    trust_identity = "public-registry.v1",
    refresh_identity = ctx["attr"].get("refresh") or "initial",
    max_bytes = 16 * 1024 * 1024,
    allow_not_found = True,
)
```

| Option | Default | Meaning |
| --- | --- | --- |
| `url` | | HTTP(S), an absolute `file://` address, or `git+https://` and `git+file://` for a repository's references |
| `destination` | | Directory that receives `body` and `response.json` |
| `trust_identity` | | Name of the trust rules this answer belongs to. Not a secret. Use a different one for each private source |
| `refresh_identity` | | Change it to fetch again. Answers never expire by themselves |
| `max_bytes` | | Largest accepted response |
| `integrity` | `None` | Expected digest, as in `download` |
| `record_sha256` | `False` | Add the SHA-256 digest of `body` to `response.json` as `sha256`. The body may then be as large as an archive |
| `authorization_env` | `None` | Environment variable that holds the `Authorization` header, or `Bearer NAME`, as in `download` |
| `request_headers` | `{}` | Extra headers with lowercase names. Never put a secret here |
| `response_headers` | `[]` | Lowercase names of headers to keep in `response.json` |
| `allow_not_found` | `False` | Return a 404 as an answer |
| `capture_errors` | `False` | Return other HTTP and network errors as answers |
| `follow_redirects` | `False` | Follow at most ten requests. Never from HTTPS to HTTP, and without the authorization header on another origin |
| `cache_only` | `False` | Fail instead of contacting the source when nothing is cached. An infrastructure provider's cache still counts |
| `memory_bytes` | default estimate | Memory to reserve. Also limits the response to a sixteenth of it |
| `git_revision`, `git_object_prefix` | `None`, `False` | Resolve one commit; see below |

`response.json` holds `version = 1` and a `status`:

| `status` | When | Other fields |
| --- | --- | --- |
| `found` | Success | `headers`, when requested: each present name mapped to a list of values |
| `not_found` | 404 with `allow_not_found`; 404 or 410 with `capture_errors` | `http_status` with `capture_errors` |
| `error` | Any other failure with `capture_errors` | `error_kind`: `http`, `transport` or `timeout`; `http_status` when there was a response |

`body` is empty unless the status is `found`. With `capture_errors`, a 403 that says
the request limit is used up is an `error` too. Other 401, 403 and 407 responses, proxy
refusals, invalid options, size limits and a wrong digest always fail. Header
options hold at most 64 KiB and 128 names or values, with names up to 256 bytes.
Credential, routing and transport headers are rejected. Addresses cannot contain
credentials or a fragment.

For Git addresses, `body` is the raw output of `git ls-remote --symref`. With
`git_revision`, it is the full commit ID that the expression resolves to and a
newline. The expression can be a short ID, a tag or an ancestor such as `main~1`,
up to 4096 bytes, without spaces, options or path selectors. An expression that
does not resolve fails. `git_object_prefix = True` requires the expression to start
with 4 to 64 hexadecimal digits that match exactly one object, so a branch with
such a name is never used. Git addresses do not accept header options,
`allow_not_found`, `capture_errors`, `follow_redirects`, `integrity`,
`record_sha256` or `authorization_env`.

When several builds ask at once, one answer wins and all of them use it. This needs
a cache that can create a record only if it does not exist yet. The local cache can.
An infrastructure provider whose cache cannot makes the action fail.

## Deferred Action Planning

`expand_actions(implementation, inputs, outputs, args, *, presentation = None, read_artifacts = None)`
declares actions that depend on the result of an earlier one, such as a compiler's
dependency scan:

```starlark
def finish_plan(ctx):
    scan = json_decode(host_file_read(workspace_root() + "/" + ctx["inputs"][0]))
    run_action(
        argv = [ctx["args"]["compiler"]] + scan["arguments"],
        inputs = scan["inputs"],
        outputs = ctx["outputs"],
    )

def _compile_impl(ctx):
    scan = declare_output("scan.json")
    out = declare_output("app")
    run_action(argv = ["scanner", "-o", scan], inputs = glob(ctx["srcs"]), outputs = [scan])
    expand_actions("finish_plan", [scan], [out], {"compiler": "compiler"})
    return {"label_id": ctx["label"]["id"], "default_output": out}
```

`implementation` is the name of a public function in the same module. Struo calls
it after the earlier actions finish. List every file it reads in `inputs`,
including files from dependencies, because Struo restores only those from the
cache.

The function receives `ctx["args"]`, `ctx["inputs"]`, `ctx["outputs"]`,
`ctx["build_dir"]`, `ctx["execution"]`, and `ctx["label"]` with `id` and `package`.
It declares ordinary actions that write every promised output. It returns `None`,
or one diagnostic with `code`, `message`, `target`, `attribute` and `repairs`. It
cannot call `expand_actions` again.

`struo query` shows the scan and the planning step, not the actions they lead to.
The planner runs on every build, and its actions use the cache as usual.

### Read a file from the command that wrote it

Use `read_artifacts` when the planner must read exactly what a command wrote, not a
file that something else may have changed. It maps paths to byte limits:

```starlark
expand_actions("finish_plan", [scan], [out], {}, read_artifacts = {scan: 1024 * 1024})
```

The planner then reads `ctx["artifacts"][scan]["text"]` and
`ctx["artifacts"][scan]["digest"]`.

- Each path must be in `inputs` and must be an output of an earlier command in the
  target. One call reads up to 64 files and 8 MiB of UTF-8 text.
- The command must have `cacheable = False` and `sandbox = "off"`, with network
  access, and without `intermediate`, `inherit_parent_env`, `stdout`, `stderr` or
  argument files. All its outputs must be regular files.
- Struo runs it in a new directory with copies of its inputs. This does not protect
  the rest of the computer.

If the command must run in the workspace itself, set
`private_artifact_outputs = True` and pass `private_path(output)` as one whole
argument. The same rules apply, `success_exit_codes` must be `[0]`, and `stdout`
and `stderr` may be separate declared outputs. If the command fails, changes it made
to the workspace remain.

## Local execution state

Some compilers keep their own files between runs to do less work. Local execution
state gives an action a private directory for them. When a command can't build without
that directory, people turn state on in the
[root manifest](/reference/manifest#local-execution-state). Check for it first, and
keep the ordinary command when it is off:

```starlark
state = None
argv = ["compiler", "source", "-o", output]
if local_execution_state_enabled():
    state = local_execution_state(
        namespace = "example.compiler-state.v1",
        key = [ctx["label"]["id"], "compile"],
        compatibility = {"compiler": compiler_identity, "options": options},
        estimated_growth_bytes = growth_estimate,
    )
    argv.extend(["--state-directory", state["path"]])
run_action(argv, inputs = ["source"], outputs = [output], local_state = state)
```

`local_execution_state_enabled()` returns `False` outside analysis, and both
`local_execution_state_enabled()` and `local_execution_state(...)` fail if
called during graph resolution.
`local_execution_state(...)` returns a dictionary with `path`, `compatibility`,
`estimated_growth_bytes` and the optional fields you set:

| Option | Meaning |
| --- | --- |
| `namespace` | Versioned name of 1 to 128 ASCII letters, digits, `.`, `-` or `_` |
| `key` | JSON data that names this state within the target, up to 64 KiB. One action owns each key |
| `compatibility` | JSON data, up to 64 KiB. A change starts from an empty directory. Include the compiler, options, environment and dependency identities |
| `estimated_growth_bytes` | Positive integer: how much the directory may grow |
| `compatibility_inputs` | Inputs that only exist once the build runs and whose content is part of the compatibility, such as generated compiler flags |
| `timestamp_inputs` | Inputs whose modification time the compiler checks. If the content changed but the time did not move to a later second, Struo clears the state |
| `outputs` | Declared outputs mapped to files in the state directory. Struo copies them after the command succeeds. A missing file fails the action, and directories are not supported |
| `portable` | `True` when the state still works after a copy to another checkout on this computer. A new checkout then starts from a copy. Cannot be combined with `timestamp_inputs` |
| `intact_exit_codes` | Exit codes after which the state still works although the result can't be used, such as the one for errors in the source. List `0` if it also works when an input changed while the command ran. After any other such run, the next one starts from an empty directory |
| `output_dir` | Directory that holds every declared output. Lets Struo fill the state after a build; see [Fill the state before the first edit](#fill-the-state-before-the-first-edit) |

`compatibility_inputs`, `timestamp_inputs` and `outputs` hold at most 1024 entries and 64 KiB of paths each, and
`compatibility_inputs` and `timestamp_inputs` must also be in `inputs`.

Leave source and dependency contents out of `key` and `compatibility`, so an edit
reuses the state. The state directory cannot overlap any other path of the target's
actions, and `.struo/local-execution-state` is reserved. Actions that a planner
declares need their own state.

### Share results before using state

When the compiler builds an equivalent result without its state, pass the arguments
that use the state as `local_args` instead of adding them to `argv`. People then get
the state without turning it on, so check for it with `optional = True`:

```starlark
state = None
if local_execution_state_enabled(optional = True):
    state = local_execution_state(...)
run_action(
    ["compiler", "source", "-o", output],
    inputs = ["source"],
    outputs = [output],
    local_state = state,
    local_args = ["--state-directory", state["path"]] if state else [],
)
```

Struo then looks for a result of `argv` alone, which your team or CI may have built.
When there is none, it adds `local_args` and compiles with the state if this checkout
has built the target before. The first build runs `argv` alone, so its result can be
shared. If the state is in use, can't be written or doesn't fit on the disk, `argv`
runs alone too. An action that reads a file made with state skips the shared cache.

Both commands must produce outputs that behave the same, even if their bytes differ.
Don't use `local_args` for options that change what a program does.

### Fill the state before the first edit

The first build runs without state, so the first edit would compile from an empty
directory. Set `output_dir` and Struo runs the command once more after the build, in
the background, to fill the state and discard what it wrote. On macOS it does so only
when the `STRUO_WARM_UP` environment variable is `1`.

That run must not touch the real outputs, but many compilers only reuse their work
when the output paths stay the same. So the descriptor gains `output_link`, a path
that stays the same and that Struo points at `output_dir` for a build and at a
temporary directory for a background run. When the command uses its state, Struo
replaces each argument that is exactly `output_dir` or a declared output with the same
path through the link. An output path inside a longer argument, such as `--out=path`,
stays, so `local_args` must override it:

```starlark
state = local_execution_state(..., output_dir = ctx["build_dir"])
run_action(
    ["compiler", "source", "-o", ctx["build_dir"] + "/result", "--log=" + ctx["build_dir"] + "/log"],
    inputs = ["source"],
    outputs = [ctx["build_dir"] + "/result", ctx["build_dir"] + "/log"],
    local_state = state,
    local_args = ["--state-directory", state["path"], "--log=" + state["output_link"] + "/log"],
)
```

On Linux, a command that uses its state may also find no earlier files at
`output_link`. When a declared output directly in `output_dir` has 64 MiB or more,
Struo points the link at an empty directory, because creating a large file can be
faster than replacing one. Directories inside `output_dir` stay reachable. Once the
command succeeds, Struo swaps its files with the old ones. After an error or an
interrupted build, the old ones stay. An output must therefore not record the
directory that `output_link` leads to, as a library path relative to the program
would. This doesn't apply to an action with
`depends_on_prior_actions`, or when an output in that directory is also an input or
a ready output.

`output_dir` needs `local_args`, must contain every declared output, and can't be
combined with `outputs`. Struo skips the background run for commands that use
secrets, inherit the environment, redirect their output to a file or set
`clean_paths`. Leave `output_dir` out when the command writes other files next to its
outputs.

### Where state works

State works for local actions on Linux and macOS. For remote execution and sandboxes,
`local_execution_state_enabled()` returns `False`, so the ordinary command runs. With
`optional = True` it also returns `False` in CI, unless `struo.star` turns state on. A
target kind that declares state without checking it fails there.
Mutable state stays in the workspace. Results can use the machine's local cache.
When an action declares the same generated file as an input and output, Struo
checks the input digest before the action replaces the file. This lets a signing
step read an unsigned binary and publish the signed binary at the same path.

The command and its child processes must keep inherited file descriptors open
and stop writing before they report success.

## Providers

The dictionary an implementation returns is the target's contract with everything
that depends on it. Return JSON data and transitive sets, with small, documented
fields such as output paths, flags and inputs. Declare in `providers` the names
that dependents ask for in `dep(...)`.

These fields have a meaning to Struo or to several kinds:

| Field | Meaning |
| --- | --- |
| `label_id` | `ctx["label"]["id"]`, so a consumer can name the target |
| `default_output` | The main output |
| `files`, `source_tree_paths` | Files for other targets' `srcs`; see [Generated Sources](#generated-sources) |
| `struo_executable`, `executable` | A program; see [Executables](#executables) |
| `container_image`, `layout` | A container image; see [Container images](#container-images) |
| `artifact_info` | Files to export or publish; see [Artifact providers](#artifact-providers) |
| `test_info` | A test run; see [Script-backed Test Target Kinds](#script-backed-test-target-kinds) |
| `lint_info` | An analyzer run; see [Lint Target Kinds](#lint-target-kinds) |
| `affected_inputs`, `affected_input_patterns` | Extra workspace-relative files or directories, and globs, that select this target's tests when they change. Globs also match deleted files |
| `action_completion_outputs` | Outputs to release early; see [Start before dependencies finish](#start-before-dependencies-finish) |
| `materialize_before_dependent_analysis` | `True` restores this target's outputs from the cache before its dependents are analyzed. Use it when they read the files during analysis. Cannot be combined with early outputs |
| `user_command` | `True` says that the target runs a command its author wrote. When the result came from the shared cache and a target that depends on it fails, Struo names it in a hint, because files it wrote outside its outputs are missing |

If a library needs different files to link and to run, return two fields. For files
to package at run time, keep the owning target, the path in the bundle, the module
name and all output files together, so the final step can copy and sign them.

Put tool versions and compiler paths that should invalidate results in
`toolchain_identity`. Never put secrets in arguments, provider fields or names.

### Executables

Return `struo_executable` for a program that other targets run or package. The
helper builds both fields:

```starlark
def _tool_impl(ctx):
    binary = declare_output("tool")
    run_action(argv = ["compiler", "-o", binary], outputs = [binary])
    provider = {"label_id": ctx["label"]["id"], "default_output": binary}
    provider.update(_struo_executable_fields(
        binary,
        runtime_files = [],
        os = "linux",
        architecture = "arm64",
        linkage = "static",
    ))
    return provider
```

`struo_executable` is `True`. `executable` holds `path`, `runtime_files`, `os`,
`architecture`, `variant` and `linkage`, which defaults to `"unknown"`. A consumer
asks for the provider and does not need to know the language:

```starlark
deps = [dep("programs", ["struo_executable"], "Programs to package.")]
```

### Container images

The image kinds, such as [`oci_image`](/reference/prelude/oci_image) and
[`dockerfile_image`](/reference/prelude/dockerfile_image), return
`container_image = True` with these fields:

| Field | Value |
| --- | --- |
| `layout` | Directory in the Open Container Initiative image layout. A `dockerfile_image` has it only when its builder can export one |
| `archive` | Archive that a container engine can load |
| `platform` | The image's platform |
| `tag`, `tags` | The first name, and all names |
| `onbuild` | Whether the image declares `ONBUILD` triggers, or `None` when unknown |

`dockerfile_image` adds `execution_mode`, and `fallback_reason` when automatic mode
used whole-file execution. To write an image from your own kind, use
`write_archive` for layers and pass them to `oci_layer`.

### Values from built-in kinds

| Provider | Fields |
| --- | --- |
| `java_library` | `transitive_compile_jars`, `transitive_runtime_jars`; `transitive_asset_roots`, `transitive_asset_files` and `transitive_android_native_libraries` for content from Android archives |
| `apple_application` | `app_executable` and `app_files`. Use them instead of building paths, because the bundle layout differs by platform |
| `apple_framework` | `swift_testing` and `xctest_support`: whether importing it needs the platform's test frameworks |
| C libraries | Headers, include directories, defines, libraries, archives and data as transitive sets, such as `transitive_headers`; `transitive_linkopt_groups` beside the flat `transitive_linkopts` |
| `rust_crate` | `rlib` and `transitive_rlibs`; `rmeta` and `transitive_metadata`, when the compiler released metadata; `transitive_sources`. The `transitive_` fields are transitive sets |
| `javascript_dependency_set` | See [JavaScript workspace builds](#javascript-workspace-builds) |
| `apple_generated_files` | See [Apple Generated Files](#apple-generated-files) |
| `swift_package_plugin` | See [Swift Package Plugin](#swift-package-plugin) |

Read a field that may be a list or a set with `_transitive_list(value)`.

### Apple Generated Files

The Xcode resolver sets `_xcode_generated_test_imports` on `apple_test_bundle`
when a shell script produces Swift sources. It also sets it on `apple_library`
and `apple_framework` when the project enables testing search paths. This
allows imports during compilation without declaring that downstream targets
use either test framework. Leave this attribute to the resolver.

[`swift_package_build_tools`](/reference/prelude/swift_package_build_tools) returns
`apple_generated_files` to `apple_library`, `apple_application`,
`apple_test_bundle` and `swift_macro`:

| Field | Value |
| --- | --- |
| `label_id` | The target |
| `generated_files_root` | Workspace-relative directory of the generated files |
| `generated_target_name` | The package target the files belong to |
| `generated_build_role` | `tools` for this computer, or `destination` |
| `generated_clang_flags` | JSON flag lists keyed by `c` or `cxx` |
| `build_tool_replies` | One JSON file per plugin with the messages it sent, when Struo plans the plugins |
| `build_tool_manifest` | The planning manifest, when the Swift toolchain plans them |

Exactly one of the last two is present. Read it after the dependency finishes,
through a [planner](#deferred-action-planning). It lists the outputs that commands
declared and the files that commands which run before the build left behind.
Compile the sources, add the headers to the search paths and inputs, and package
the resources.

### Swift Package Plugin

[`swift_package_plugin`](/reference/prelude/swift_package_plugin) compiles one
build-tool plugin and returns these fields to `swift_package_build_tools`. Paths
are workspace-relative:

| Field | Value |
| --- | --- |
| `label_id` | The target |
| `plugin_name` | Name of the plugin |
| `plugin_executable` | The compiled plugin |
| `plugin_host` | The program that exchanges messages with it |
| `plugin_tools` | Each tool's `path` and supported `triples`, by the name the plugin asks for |
| `plugin_search_directories` | Directories to search for tools |

### Artifact providers

To support `struo artifact` export and publication, declare
`verb("artifact", ["default", "artifact"])` and the `struo_artifact_info` provider,
and return:

```starlark
{
    "artifact_info": {
        "schema": "struo.artifact_info.v2",
        "automatic_publication": False,
        "artifacts": [{
            "name": "product",
            "payloads": {"content": {"path": output, "media_type": "application/zip"}},
            "interfaces": {},
            "selectors": {"os": "linux", "arch": "aarch64"},
        }],
    },
}
```

| Field | Rules |
| --- | --- |
| `artifacts` | 1 to 128 records |
| `name`, and payload names | 1 to 128 ASCII letters, digits, `.`, `_` or `-` |
| `payloads` | 1 to 128 per artifact. Each `path` is a declared output file in the workspace, also after following links. Package a directory with `write_archive` |
| `interfaces` | At most 32. Versioned names mapped to `{"payload": "content", "spec": {...}}`. The payload must exist. Unknown interfaces are kept and nothing runs them |
| `selectors` | At most 32 facts that tell variants apart, such as the platform |
| `automatic_publication` | `True` lets a build publish everything in the record |

The provider's metadata, and each exported metadata document, hold at most one
mebibyte.

Add `"optional": True` to a payload that may not exist, such as an icon, and write
an empty file when there is none. Struo then leaves it out, along with each
top-level `spec` entry whose key ends in `_payload` and names it. An interface's own
`payload` cannot be optional.

`automatic_publication = True` is not enough to publish from a build. The
workspace must set `publish_on_build`, and someone must allow the destination with
`struo artifact publish <target> --allow-on-build`. The setting needs
`struo.artifact_info.v2`; `v1` rejects it. Explicit export and publication work
without it. See [Artifacts](/guide/infrastructure/artifacts).

Declare packaging actions only when `ctx["verb"] == "artifact"`, so an ordinary
build does not package anything.

## Host Globals

Resolvers, implementations and planners can read the computer that runs Struo with
these functions. They work while the graph loads or a target is analyzed. While a
schema loads they return an empty value. Deferred callbacks can read files but
cannot run commands.

Struo records each answer. A later command asks the same questions, and analyzes
again when an answer changed.

Modules are trusted code, because `host_command` runs programs while the graph
loads. Load modules only from sources you trust. A discovery command must give the
same answer each time and must not change the project or its outputs. Temporary
files belong under `.struo/tmp`. Do builds and downloads in actions.

### Platform, environment and tools

```starlark
compiler = host_which("cc")
flags = host_env("CFLAGS", default = None)
```

| Function | Returns |
| --- | --- |
| `host_os()`, `host_arch()` | Names such as `linux` and `x86_64` |
| `workspace_root()` | Absolute path of the workspace |
| `host_env(name, default = "", *, preserve_absence = False)` | One variable, or `default` when unset. `default = None` tells an unset variable from an empty one, and `preserve_absence = True` is short for that. A value that is not UTF-8 fails |
| `host_env_snapshot(name, *, include_value = False)` | `{"state": ..., "value": ...}`; see below |
| `host_environment_sha256()` | A digest of the whole environment. Any change to any variable changes it. Call it before a command whose answer depends on variables you cannot name |
| `host_which(name)` | Absolute path of a tool. Fails when it is missing |
| `host_which_optional(name)` | The same, or `""` when it is missing |
| `host_path_executable(name, cwd = None)` | The first match on `PATH` alone, without the workspace's tool versions, or `""` |
| `analysis_warning(message)` | Nothing. Prints a warning. It is not repeated when the analysis is reused |

`host_env_snapshot` returns a `state` of `{"kind": "absent"}` or
`{"kind": "sha256", "digest": "..."}`, which fits an environment guard in a
[source update](#explicit-source-publication). `value` is `None` unless
`include_value = True` and the value is UTF-8. Struo stores the name and digest,
never the value.

`host_path_executable` takes a plain file name. It checks relative and empty `PATH`
entries against `cwd`, an absolute path, and returns the first match even when it is
relative. It needs a Unix system.

### Run a discovery command

`host_command(argv, env = {}, cwd = None, merge_stderr = False, check = True, max_output_bytes = None, *, read_only_workspace = False, allow_network_bind = False, files = {})`
runs a command and returns its standard output:

```starlark
version = host_command([host_which("cc"), "--version"]).split("\n")[0]
```

| Option | Meaning |
| --- | --- |
| `cwd` | Absolute path, usually built from `workspace_root()` |
| `merge_stderr` | Add standard error to the result |
| `check` | `False` returns the output when the command fails, instead of failing |
| `max_output_bytes` | Raises the limit of 16 MiB |
| `files` | Relative paths mapped to text, for large inputs. `{{struo.command_files}}` in an `env` value becomes their directory. At most 4096 files and 16 MiB. Struo stores the text, so never pass a secret. Cannot be combined with `read_only_workspace` |
| `read_only_workspace` | Run without network access and with writes limited to a private directory |
| `allow_network_bind` | With `read_only_workspace`, also allow creating and binding a socket |

The command gets no standard input and must finish within five minutes. On Unix,
Struo ends any process left in its group. A command must not start a process that
detaches itself.

With `read_only_workspace = True`, the first argument must be an absolute path. The
command receives only the variables in `env`. `TMPDIR`, `TMP` and `TEMP` name the
private directory, and `HOME` does too unless you set it. Use
[`private_path`](#outputs-and-paths) to name files in it. On Linux (x86-64 and
arm64), Struo records what the command reads, so read-only queries can reuse the
result without running it. On other systems, or when the command connects a
socket, they cannot. If the computer cannot enforce the protection, the command
does not run.

### Keep the result of a slow command

`host_cached_command(argv, inputs, env = {}, cwd = None, check = True, identity = None, *, files = {}, merge_stderr = False)`
keeps the output across commands until something you listed changes:

```starlark
graph = host_cached_command(
    [tool, "print-graph"],
    inputs = [workspace_root() + "/project.lock"],
)
```

| Option | Meaning |
| --- | --- |
| `inputs` | Absolute paths of every file and directory the command reads. A directory counts with everything below it |
| `cwd` | Absolute path. Defaults to the workspace root |
| `identity` | Extra text for the key, such as the result of a recorded walk, to notice added and removed files |
| `files` | As in `host_command`, and `{{struo.command_files}}` also works in `argv` |
| `check` | With `False`, a failing command returns its output, which is not kept |

The program, inputs, working directory and `env` select the answer. Struo also
runs the command again under an environment it has not seen, and remembers up to 16
environments for the same output. Values of `env` are not stored. The time limit is
that of `host_command`, and output holds at most 16 MiB. Do not use this for a
command with side effects.

### Lock a shared directory

`host_with_lock(name, callback)` calls a function without arguments while it holds
a lock that other Struo processes in the workspace respect, and returns the
function's result. Use the same name in every reader and writer of a shared
directory. Only resolvers can call it, and calls cannot be nested.

### Check out a repository while loading

| Function | Effect |
| --- | --- |
| `host_git_checkout(url, revision, path, cache_root)` | Check out one commit |
| `host_git_checkouts(repositories, cache_root)` | Check out a list of `{"url": ..., "revision": ..., "path": ...}` at the same time |

`revision` is a full commit ID. `path` is an absolute path inside the workspace, and
`cache_root` is an absolute path for shared repositories, which must stay in place
while the checkouts are used. In a list, the paths must be different and not contain
each other. A checkout of another address at `path` fails. Both return `None`.
Prefer [`git_acquire`](#get-source-from-git) when an action can do the work.

### Read files and directories

These take paths on the computer. Build workspace paths with `workspace_root()`.

```starlark
lock = host_file_read(workspace_root() + "/project.lock", optional = True)
```

| Function | Returns |
| --- | --- |
| `host_file_read(path, *, capture_errors = False, optional = False, max_bytes = None)` | UTF-8 text of a file, at most 16 MiB. `max_bytes` lowers the limit |
| `host_file_contains(path, needle)` | Whether the text occurs in the file, at most 16 MiB |
| `host_file_cms_content(path)` | The text inside a signed [CMS](https://www.rfc-editor.org/rfc/rfc5652) message, at most 16 MiB. The signature is not checked, so do not trust the content |
| `host_file_sha256(path)`, `host_tree_sha256(path)` | Digest of a file, or of a directory's contents and structure |
| `host_file_size(path)` | Size in bytes |
| `host_file_mode(path)`, `host_path_mode(path)` | Unix permission bits of a file, or of a file or directory |
| `host_file_exists(path, *, no_follow = False)` | Whether a regular file exists |
| `host_directory_exists(path, *, no_follow = False)` | Whether a directory exists |
| `host_path_exists(path)` | Whether anything exists there, including a link |
| `host_symlink_target(path)` | Where a link points, as written, or `""` |
| `host_path_canonicalize(path)` | The real path of an existing file or directory |
| `host_path_is_within(path, root)` | Whether one existing path is inside another, after following links |
| `host_read_dir(path, *, exclude = [], max_entries = None)` | Sorted names in a directory, or `[]` when it is missing |

- `no_follow = True` returns `False` for a symbolic link at that path.
- `host_file_read(capture_errors = True)` returns `{"value": ..., "error": ...}`,
  with an error when the text is not UTF-8. A missing or oversized file still fails.
  With `optional = True`, any read failure returns `None`, or the error record, and
  this analysis is not reused.
- `host_read_dir(exclude = [...])` also ignores later changes to those names. Use it
  for build directories. `max_entries` returns
  `{"entries": [...], "complete": bool}` and stops after that many entries, counted
  before exclusions. `complete` is false when names are missing.
- `host_tree_sha256` rejects a link that leaves the directory and names that are not
  UTF-8.
- Paths and link targets that are not UTF-8 fail. The two mode functions need a Unix
  system and do not report owners.

A digest identifies a file on this computer. It does not send the file to another
one.

### Find source files

```starlark
sources = glob(ctx["srcs"], exclude = ["**/*_test.c"])
```

| Function | Returns |
| --- | --- |
| `glob(patterns, exclude = [], *, symlinks = None, ignore_files = [], ignore_symlinks = False, workspace_relative = False)` | Sorted workspace-relative paths of matching files in the package |
| `walk_files(root, excluded_paths = [], excluded_names = [], include_empty_directories = False, *, workspace_relative = False)` | Every file and link below a directory of the package |
| `walk_symlinks(root, excluded_paths = [], excluded_names = [], *, workspace_relative = False)` | One string per link: its path and its target, separated by a NUL character |
| `walk_workspace_files(root, excluded_paths = [], excluded_names = [])` | Like `walk_files`, from a workspace-relative directory |
| `glob_matches(pattern, path)` | Whether a path matches, without reading the disk |
| `glob_components(pattern)` | The pattern's path segments, without reading the disk |

In a pattern, `*` and `?` stay within one segment and `**` crosses segments.
Matching is case-sensitive, and a leading dot is an ordinary character. An invalid
pattern fails. `glob_components` keeps a separator inside `[...]` and keeps empty
segments.

| `glob` option | Meaning |
| --- | --- |
| `workspace_relative` | Patterns and exclusions start at the workspace root. For a walk, `root` does |
| `ignore_files` | Names such as `.gitignore` whose rules also remove matches, as Git applies them. Only files in the workspace count, never your global ignore file |
| `ignore_symlinks` | Leave out matches that are links |
| `symlinks = "reject"` | Fail when a match, or a directory above it, is a link. Cannot be combined with the two options above |

`glob` returns a path from a `srcs` dependency as written, even before the file
exists. It leaves out `.struo` directories unless a pattern in the root package
starts with `.struo/`.

For the walks, `excluded_paths` are relative to `root`, and excluded directories are
not entered. `include_empty_directories = True` also returns directories without
entries, so a copy keeps them. No walk follows links. Names that start with
`.struo-scratch-` never appear.

### Decode and encode data

These functions read only their arguments. A decoder fails on invalid input unless
you capture the error.

```starlark
manifest = toml_decode(ctx["files"]["project.toml"])
result = json_decode(text, capture_errors = True)
if result["error"]:
    fail(ctx["label"]["id"] + ": " + result["error"])
```

| Function | Notes |
| --- | --- |
| `json_decode(src, *, trailing_commas = False, comments = False, capture_errors = False, report_duplicates = False, report_order = False, toolchain_paths = False)` | See below |
| `json_encode(value)` | Compact text with sorted keys. Accepts `None`, booleans, integers, strings, lists and dictionaries with string keys, up to 128 levels deep |
| `toml_decode(src, *, capture_errors = False)` | At most 16 MiB |
| `yaml_decode(src, *, capture_errors = False, mapping_entries = False)` | Scalar keys become strings, and keys that then collide fail. `mapping_entries = True` needs a mapping at the root and returns `[[key, value], ...]` in source order |
| `hcl_decode(src)` | `None` for invalid HCL. Expressions stay as text. At most 16 MiB |
| `plist_decode(src, *, format = "xml", toolchain_paths = False)` | A property list. Dates become RFC 3339 strings and data becomes Base64. At most 256 levels. `format = "openstep"` reads the old ASCII format, where every scalar is a string and octal escapes above `\177` fail |
| `plist_encode(value)` | An XML property list, in insertion order. Accepts dictionaries with string keys, lists, tuples, strings, integers, floats and booleans |
| `xml_decode(text, *, preserve_comments = False)` | See below |
| `select_lines(text, *, key = None, needles = None, max_lines = None, max_line_chars = None)` | Matching lines of a large text; see below |

`capture_errors = True` returns `{"value": decoded, "error": None}`, or
`{"value": None, "error": message}`. Going over a size limit always fails.

`json_decode` options:

| Option | Meaning |
| --- | --- |
| `trailing_commas` | Accept a comma after the last value |
| `comments` | Accept `//` and `/* */` comments. At most 16 MiB |
| `report_duplicates` | Return `value` and `duplicates`. Each duplicate has `path` (a list of keys and indexes), `key`, `previous` and `value`. The last one wins in the decoded value |
| `report_order` | Return `value` and `object_keys`, which maps a JSON Pointer to the member names in source order, with `""` for the root |
| `toolchain_paths` | Turn placeholder text back into [toolchain paths](#toolchains-with-committed-facts). Also on `plist_decode` |

The two reports accept at most 16 MiB of source, 32,768 records and 16 MiB of
metadata, and are empty after a captured error. Both add `error` with
`capture_errors`.

`xml_decode` returns records with `name`, `attributes`, `text` and `children`, and
`comments` when you ask for them. `text` leaves out the children's text and does not
say where they stood in it. It reads XML 1.0 in UTF-8. ASCII text may declare
US-ASCII, ISO-8859-1, latin1 or windows-1252. Document type definitions, external or
unknown entities, invalid namespaces, XML 1.1 and entity references in namespace
declarations fail. It accepts 4 MiB of source, 64 levels, 32,768 elements, 128
active namespaces, 2 MiB of decoded text and 16 MiB of expanded attribute names.

`select_lines` returns
`{"lines": [...], "total_lines": int, "exceeded_lines": bool, "exceeded_line_chars": bool}`.
`lines` holds the lines that are not blank and contain one of `needles`, or all such
lines without `needles`. With `key`, `text` is a dictionary and `text[key]` is read.
`max_lines` and `max_line_chars` apply to the whole text, and `lines` is empty when
one is exceeded.

### Work with text, addresses and digests

```starlark
digest = content_digest(text, "sha256", output_encoding = "base64")
```

| Function | Notes |
| --- | --- |
| `content_sha256(text)` | SHA-256 as hexadecimal |
| `content_digest(text, algorithm, *, input_encoding = "utf8", output_encoding = "hex")` | `sha1`, `sha256`, `sha384`, `sha512`, `blake3` or `xxh3_64`. Input is `utf8`, `utf16le` or `hex`. Output is `hex`, `base64`, or `decimal` for `xxh3_64`. Do not use `xxh3_64` for security |
| `url_normalize(text, *, capture_errors = False)` | The standard form of an absolute address. Relative addresses and invalid hosts or ports fail |
| `percent_decode(text)` | Decodes once. `+` and malformed escapes stay. Invalid UTF-8 fails |
| `form_urlencode(pairs)`, `form_urldecode(text, *, lossy = False)` | Form data as ordered pairs of strings, with duplicates kept. `lossy = True` replaces invalid UTF-8 |
| `unicode_normalize(text, *, form = "NFC")` | `NFC`, `NFD`, `NFKC` or `NFKD` |
| `unicode_is_xid(text, *, position = "start")` | Whether one character can start an identifier, or continue one with `position = "continue"`, in Unicode 17 |
| `freeze(value)` | An immutable copy. Cycles fail |

### Isolated supplied-source evaluation

`evaluate_starlark` runs Starlark text that you pass in, such as another build
system's configuration. The text cannot reach files, processes, the network or
actions.

```starlark
values = evaluate_starlark(
    source = ctx["files"]["settings.bzl"],
    bindings = {"HOST": host_os()},
    exports = ["VERSION"],
    modules = {},
)
version = values["VERSION"]
```

`starlark_loads(source, *, keyword_only_arguments = False, top_level_statements = False)`
returns the names in the text's `load` statements, in order and with duplicates,
without running it. It accepts 1 MiB and 16,384 loads.

`evaluate_starlark(source, *, ...)` takes:

| Option | Default | Meaning |
| --- | --- | --- |
| `bindings` | | Names for the root source, with JSON values |
| `exports` | | Names to return, at most 256 |
| `modules` | | Text of every file that can be loaded, keyed by its load name |
| `load_aliases` | `{}` | For each source, load names mapped to keys of `modules`. The root is `<source>`. At most 65 sources and 16,384 aliases. Unknown names fail |
| `preamble` | `""` | Source that runs before the root |
| `module_preamble` | `""` | Source that runs before each module |
| `api` | `""` | Source that runs once, first, with the root's bindings. Its public names become globals everywhere. It cannot load modules |
| `recording` | `False` | Collect values that the source passes to `record_intent(value)` |
| `capture_errors` | `False` | Return a runtime error instead of failing |
| `keyword_only_arguments` | `False` | Accept `def f(*, name)` |
| `top_level_statements` | `False` | Accept `if` and `for` at the top level |
| `limits` | `{}` | Raise the limits below |

It returns the exports by name. With `recording = True` it returns
`{"exports": {...}, "records": [...]}`. `capture_errors = True` adds `error`, which
is `None` or text, and keeps what was collected before the error. If a loaded module
fails, `exports` is empty. Syntax, load, limit and conversion errors always fail.

| Limit | Default | At most |
| --- | --- | --- |
| `source_bytes` | 1 MiB | 64 MiB |
| `modules` | 64 | 16,384 |
| `heap_bytes` | 16 MiB | 4 GiB |
| `ticks` | 1,000,000 | 100 billion |
| `json_bytes` | 1 MiB | 512 MiB |

Loads nest 32 deep, and JSON values 64 deep with 65,536 nodes. Each call reserves 64
MiB of the memory budget, more with higher limits, and fails instead of waiting when
the memory is not free. The limits protect Struo from mistakes. They are not a
security boundary for hostile code.

The source can also use `json.encode`, `json.decode` and `set(...)` in modules, and
these functions:

| Function | Effect |
| --- | --- |
| `record_intent(value)` | Add a JSON value to `records` |
| `recorded_intents(*, match_fields = None)` | Records so far, filtered by equal top-level fields |
| `opaque_record(fields)` | A read-only record with at most 256 fields. Equal only to itself |
| `opaque_lookup(values)` | A read-only map with indexing, `in` and `get(key, default = None)`, but no iteration or length. At most 256 entries with keys up to 1,024 bytes |
| `invocation_proxy(fields, handler, on_export = None)` | An object with fixed fields, where calling any other member runs `handler(name, args, kwargs)`. At most 256 fields and 256 arguments, with names up to 1,024 bytes |
| `api_callable(handler, data = None, on_export = None)` | A function value. Calls run `handler(args, kwargs)`. Equal only to itself |
| `api_record(fields = {...}, items = None, data = None, identity = None, text = None, operators = False, truthy = True, structural_equality = False)` | A read-only record; see below |
| `api_data(value)` | The hidden `data` of an `api_callable` or `api_record`, or `None` |
| `api_callable_parameters(value)` | `{"names": [...], "has_kwargs": bool}`, or `None` when the value cannot be inspected |
| `evaluation_stack()` | `{"module": ..., "frames": ...}`: the current source and the calling sources, outermost first. The shared source is `<api>` |
| `loaded_symbol(module, name)` | A top-level name of a module that already ran, including private names, or `None`. A module that has not run fails |

`on_export(binding_name)` runs when the value is assigned to a top-level name, once
for each assignment. Imports do not count, but assigning an imported value to a new
name does. Handlers must be functions defined in the source.

For `api_record`, `fields` are attributes, `items` answer indexing and `in`,
`identity` decides equality, hashing and order, `text` is the result of `str`, and
`truthy` is its boolean value. `structural_equality` compares records without an
identity by data and fields. With `operators`, `+` and `|` return a record whose data
is `{"operator", "operands"}`. Without `identity` or `structural_equality`, a record
equals only itself and cannot be hashed.

These objects cannot be exported or recorded. Take the plain values out first.

### Toolchains with committed facts

A toolchain family describes a tool installation, such as an SDK, that sits in
different places on different computers. The project commits a record of facts about
it. Analysis reads the record, never the installation, and the action finds the
matching installation where it runs. The root manifest declares each
[toolchain instance](/reference/manifest#toolchain-instances).

```starlark
facts = toolchain_facts("acme-sdk", schema = "acme.sdk.v1")
version = facts["variants"]["linux-x86_64"]["record"]["version"]
headers = toolchain_path("acme", "sdk", "include")
run_action(
    argv = [compiler, toolchain_arg("--include={}", headers), "-o", out, "main.c"],
    inputs = ["main.c"],
    outputs = [out],
    requires_toolchain = [toolchain_requirement("acme", "linux-x86_64", [])],
    display_name = "Compile with Acme " + version,
)
```

`toolchain_facts(family, *, schema, reads = [], instance = None)` returns the
record of the instance the target uses, or `None` when the workspace declares none.
`schema` is the record format the family writes, and `reads` lists older formats
that load with a warning. `instance` names one instance, usually from an attribute
called `toolchain`. The family's own fields are in `variants`, by platform, under
`record`. Files that belong to the record are in `sidecars`, by name.

| Error | Cause |
| --- | --- |
| `toolchain_facts_stale` | The record does not match the instance, its digest or a sidecar. The message names the refresh command |
| `toolchain_facts_unsupported` | The record has a newer format |

Paths and requirements:

| Function | Returns |
| --- | --- |
| `toolchain_path(instance, root, path)` | A path inside one root directory of an instance. The facts must cover it. It has `parent()` and `join(relative)`, and can be compared, sorted and used as a key. String operations fail |
| `toolchain_arg(template, *paths)` | One argument with each `{}` replaced by a path |
| `toolchain_text(value)` | Text for a path or argument, for code that joins strings |
| `is_toolchain_path(value)` | Whether the value is such a path |
| `toolchain_path_parts(value)` | `(instance, root, path)` |
| `toolchain_requirement(instance, platform, components, *, identity = "evidence")` | An entry for `requires_toolchain`. `components` lists the parts the action uses, or `[]` |

Use the paths in `argv`, `env` and argument files. Text from `toolchain_text` is
checked the same way: a path in it ends at whitespace or one of `:;,="'(){}` and
`#`. Host functions and `write_path` reject it.

An action must require each instance it names and each component whose roots it uses,
and all its requirements name the same platform. The digests of the installation's
files, its `action_env` and the instances it depends on enter the cache key.
`identity = "values"` adds the checked selector values. Refreshing the record of an
unchanged installation keeps the results. `env` cannot set a variable that the
record's `action_env` controls.

| `run_action` option | Meaning |
| --- | --- |
| `requires_toolchain` | List of requirements |
| `relocatable` | `True` promises that no output contains the installation's location, so other computers can reuse them |
| `normalize_roots` | Outputs in which Struo replaces those locations with placeholders |

Struo checks the installation before and after the command, sets its `action_env`,
and gives the command a new `TMPDIR` unless `env` sets one. These errors are never
cached:

| Error | Cause |
| --- | --- |
| `toolchain_unavailable` | No installation here matches the record. The message lists those found |
| `toolchain_changed` | The installation changed while the command ran. The outputs are deleted |
| `toolchain_path_leak` | A relocatable action wrote the location into an output that `normalize_roots` does not list. The outputs are deleted |
| `toolchain_guard_unavailable` | The action would run on an infrastructure provider, does not require an instance it names, or the helper program is missing |

The helper program is installed beside `struo`. Set `STRUO_TOOLCHAIN_GUARD` if it is
somewhere else, or if you [build from an SDK](/reference/sdk#pinned-toolchains).

#### Declare a toolchain family

`toolchain_family(name, schema, roots, evidence, producer, components = {}, default_components = [], read = {}, action_env = {}, accepts = None, actions = None, docs = "")`
tells `struo edit refresh-toolchain-facts` how to write a record. Export it from a
module:

```starlark
acme_sdk = toolchain_family(
    name = "acme-sdk",
    schema = "acme.sdk.v1",
    roots = {"sdk": {"env": "ACME_SDK", "candidates": ["/opt/acme-*"]}},
    evidence = {"sdk": [{"kind": "tree", "path": "include"}, {"kind": "file", "path": "VERSION"}]},
    read = {"sdk": ["VERSION"]},
    producer = lambda selector, installation: {
        "record": {"version": installation["files"]["sdk"]["VERSION"].strip()},
    },
)
```

| Option | Meaning |
| --- | --- |
| `roots` | Each root's name mapped to `{"env": ..., "candidates": [...]}` with absolute globs, or to `{"within": root, "path": relative}` for a place inside another root. Names are unique in the family |
| `evidence` | Each root mapped to `{"kind": "file" \| "tree" \| "glob", "path": relative}` entries: the files that identify an installation |
| `read` | Each root mapped to files, inside its evidence, whose text the functions receive. A file that is missing, not UTF-8 or over 1 MiB is left out |
| `components` | Optional parts, each with its own `roots`, `evidence` and `read` |
| `default_components` | Components of an instance that lists none |
| `action_env` | Variables mapped to a list of `{"root": ..., "path": ...}` entries, or to `None` to remove the variable |
| `accepts(selector, candidates)` | Chooses an installation. `candidates` maps each root to a list of `{"files": {path: text}}`. Returns root names mapped to list positions, or text that says why none fits. Without it, the first candidate wins |
| `actions(selector, installation)` | Returns names mapped to `producer_action(...)` values, for facts that need a command's output. Names use lowercase letters, digits and `_` |
| `producer(selector, installation)` | Returns the record |

`installation` has `files`, `components` and `paths`, which maps each root to a
placeholder. `producer` also gets `outputs`, the text of each action. It returns
`{"record": {...}, "components": {name: {...}}, "sidecars": {name: value}}` with
every path relative to a root. Struo adds the roots, digests and `action_env`.

`producer_action(argv, env = {}, normalize = False)` runs without inputs or network
access, with an empty `HOME` and `TMPDIR`. Write each root with its placeholder.
Output is UTF-8 text up to 16 MiB. `normalize = True` replaces locations in the
output with placeholders; otherwise a location in the output fails with
`toolchain_path_leak`. A failing command stops the refresh with
`toolchain_producer_failed`.

These functions see only their arguments. The same installation must always give the
same record.

## Transitive Sets

A field that grows with every dependency, such as headers or libraries, gets slow
when each target copies its dependencies' lists. A transitive set holds the target's
own items and refers to its dependencies' sets:

```starlark
headers = transitive_set(
    direct = own_headers,
    transitive = [dep.get("transitive_headers") for dep in ctx["deps"]],
)
```

`transitive_set(direct = [], transitive = [])` holds strings. Entries of `transitive`
can be sets, lists of strings, or `None`, which is skipped. The items are the direct
ones, then each entry in order, with only the first occurrence of each item.

| Operation | Result |
| --- | --- |
| `set.to_list()` | The items as a list. Call it only where you need them, because it reads the whole set |
| `set.to_list(order = "topological")` | Each target's items before those of its dependencies, also when several targets share one. The default order is `"preorder"`, and other names fail |
| `bool(set)` | True when it has an item |
| `a == b` | True for the same items in the same structure |
| `len`, `in`, `+`, iteration | Fail, with a message that points to `to_list()` |

Pass a set to `run_action(inputs = ...)` and `cmd_args(...)` as it is, or inside a
list with strings. The command sees the same order as `to_list()`. The structure is
part of the cache key, so changing a list to a set can run an action once more.
Return a set in a provider field to pass it on.

Keep an option and its argument, such as `-framework Foo`, together by storing link
options in groups:

| Helper | Returns |
| --- | --- |
| `_linkopt_groups(label_id, own, transitive)` | A set with this library's options as one group |
| `_dep_linkopt_groups(dep, flat)` | A dependency's groups, or its `flat` list as one group |
| `_linkopts_of_groups(groups)` | The options as a list, each library once and before the libraries it depends on |

## Secrets

`secret(name, ...)` declares a credential by what it is for and where its value can
come from. The value is never part of the declaration. Printing a secret shows
`secret("name")`, and Struo reads the value on the computer that uses it, when
something needs it. For a walkthrough, see the [Security](/guide/security) guide.

```starlark
forge_write = secret("forge-write", sources = [
    secret_from_user_config(),
    secret_from_env("STRUO_FORGE_WRITE"),
    secret_from_command(["secret-tool", "lookup", "service", "struo-bot"]),
])
model_key = secret("model", source = secret_from_env("MODEL_API_KEY"))
```

`secret` takes exactly one of `source` and `sources`. Names use lowercase letters,
digits, `-` and `_`. Pass the secret itself to whatever uses it, never its name.

| Source | Reads | Available when |
| --- | --- | --- |
| `secret_from_env(name)` | A variable from the environment Struo started with | The variable is set, even to an empty value |
| `secret_from_command(argv, *, timeout_seconds = 30, json_path = None, version_json_path = None)` | A command's standard output, up to 64 KiB, without the last line ending | The program is found |
| `secret_from_file(path, *, json_path = None, version_json_path = None)` | A file at an absolute path outside the workspace | The file exists |
| `secret_from_user_config()` | The source that this computer's user configuration names | The configuration has an entry for the secret |
| `secret_from_provider(provider, reference)` | A secrets manager that `struo.star` declares with `secret_provider(name = ...)`; see [Secret providers](/reference/manifest/#secret-providers) | The source that the provider returns is available |

Struo uses the first available source. If that source fails, or returns fewer than 8
bytes, the secret fails. Struo never tries the next one, so a broken session is not
replaced by another credential.

| Option | Meaning |
| --- | --- |
| `json_path` | Dot-separated path of a string field, when the content is JSON |
| `version_json_path` | Path of a string or number field with the value's version, for access records. Needs `json_path` and a different field. A version has at most 128 letters, digits, `.`, `_`, `:` or `-`, and cannot contain the value |
| `timeout_seconds` | At most 300 |

A command's program is an absolute path or a plain name. Struo looks a plain name up
on `PATH` without the workspace's directories, so a program in the repository never
runs. The command starts in the root directory, with that same `PATH` and without
variables that name a workspace directory. It must exit with status 0.

The user configuration, `~/.config/struo/config.toml`, sets a computer's own source:

```toml
[secrets.forge-write]
source = { command = ["/usr/bin/security", "find-generic-password", "-s", "struo-bot", "-w"] }
```

`source` sets one of `env`, `command` (with an optional `timeout_seconds`) or `file`
(with an optional `json_path`). An entry works only for a secret that lists
`secret_from_user_config()`. Otherwise the consumer refuses it.

### Secrets in actions

`run_action(secrets = {"VAR": secret_value})` hands a secret to a command as an
environment variable:

```starlark
registry = secret("registry", sources = [
    secret_from_provider("team", "ci/registry-token"),
    secret_from_env("CI_REGISTRY_TOKEN"),
])

run_action(
    argv = ["publish", "--registry", "https://registry.example.com"],
    secrets = {"REGISTRY_TOKEN": registry},
    outputs = [receipt],
    cacheable = False,
)
```

Analysis records the secret's name and sources, never its value. Struo reads the
value when the command starts, at most once per run.

`secret_caching` decides whether the result can be reused:

| Value | Meaning |
| --- | --- |
| `"never"` | The default. Requires `cacheable = False`. The action always runs, and its outputs stay in this computer's cache |
| `"local"` | The secret is not in the cache key, and results stay in this computer's cache |
| `"identity"` | Struo reads the secret before the cache lookup and adds a fingerprint of it to the cache key. Results are shared only when the root manifest sets [`[secret_fingerprints]`](/reference/manifest#secret-fingerprints) and its variable is set. A later build always checks the secret again |

`"local"` and `"identity"` reject `cacheable = False`, and `secret_caching` without
`secrets` is an error.

- The action runs on this computer. It cannot use an infrastructure provider's
  workers, `private_artifact_outputs`, `inherit_parent_env`, `stdout` or `stderr`.
- A secret is a whole variable. `argv`, `env` and argument files cannot contain one,
  and a variable cannot be in both `env` and `secrets`. Names that change how
  programs load, such as those starting with `LD_` or `DYLD_`, are refused.
- Every action that uses a secret must declare it with the same sources.
- Struo replaces the value with `***`, raw or encoded, in the command's output and
  in failure messages. It does not change files that the command writes, so do not
  write the value into an output.
- Each use is recorded with the secret's name, the action, and the kind of source and
  provider. See [Access Records](/guide/security/access-records).

## Dependency Resolver Contract

A resolver reads text such as a lockfile while the graph loads and returns more
targets. If the owner's own `target_compatible_with` requirements are unmet,
Struo lists the owner as incompatible without reading its resolver inputs or
generating its targets. Apply the same condition to references to those generated
targets. Set the resolver with `target_kind(resolver = ...)`:

```starlark
def _resolve(ctx):
    lock = json_decode(ctx["files"]["project.lock"])
    return {
        "targets": [
            {
                "name": package["name"] + "-" + package["version"],
                "kind": "ecosystem_package",
                "deps": ["./" + dependency for dependency in package["deps"]],
                "attrs": {
                    "version": package["version"],
                    "content_hash": package["hash"],
                },
            }
            for package in lock["packages"]
        ],
        "roots": lock["roots"],
    }
```

It receives a smaller `ctx`:

| Field | Value |
| --- | --- |
| `ctx["label"]` | `package`, `name` and `id` |
| `ctx["attr"]` | The target's attributes. `ctx["attrs"]` is the same |
| `ctx["srcs"]` | Source patterns relative to the package. Paths that start with `.struo/` are relative to the workspace root |
| `ctx["files"]` | Text of the input files, keyed by path relative to the package |
| `ctx["configuration"]` | `os`, `arch` and `tokens` |
| `ctx["execution"]` | See [Selected execution context](#selected-execution-context) |
| `ctx["event"]` | The document given to `struo run --event`, or `None` for every other command |
| `ctx["requested_targets"]` | Sorted, deduplicated list of target IDs requested by the current command, or `[]` when loading the full workspace graph (such as `struo query` or `struo lock`). Resolvers may scope feature activation or emitted targets to the requested selection while keeping workspace-wide version pins unchanged |
| `ctx["configuration_preimages"]` | Paths of `struo.star` and the files it loads, mapped to the SHA-256 of the bytes Struo read, or `None` for a file that was absent. A missing key means unknown. The whole value is `None` when nothing was recorded |

`ctx["files"]` holds the files that match the target's `resolver_inputs`, or `srcs`
when that is empty. Declare `resolver_inputs` as a `list<string>` attribute to keep
binary or large sources out. A file may have 16 MiB and all files together 64 MiB.

`declared_targets(package)` returns the targets that `struo.star` declares in a
directory, before any resolver runs. Each one is a dictionary with its `name`, `kind`,
`attrs` and other fields. Pass `ctx["label"]["package"]` to read the targets declared
beside the owner.

A resolver cannot declare actions or outputs. It can run a discovery command with
the [host globals](#host-globals). The result must depend only on its inputs. For
downloads, return targets that fetch and a
[deferred graph](#deferred-graph-discovery-experimental) that reads them. Never
change source files while loading; use a [source update](#explicit-source-publication).

### What a resolver returns

Return a list of target records, or a dictionary:

| Key | Meaning |
| --- | --- |
| `targets` | Target records |
| `roots` | Names of the emitted targets that the owner depends on. Without it, the owner depends on all of them |
| `attrs` | Extra attributes for the owner. They cannot replace a value set in the manifest |
| `owner_srcs` | Literal package-relative paths to add to the owner's sources |
| `dependents` | Which emitted target a dependent uses instead of the owner. See [Give each dependent its own target](#give-each-dependent-its-own-target) |
| `fallback_targets` | Records without dependencies or a resolver of their own, used only where no other target has the same name. The first one wins, and extra ones are dropped when the graph is full. They are never roots |
| `deferred` | [`defer_graph`](#deferred-graph-discovery-experimental) requests |

A target record accepts `name`, `kind`, `deps`, `dependencies`, `srcs`,
`visibility` and `attrs`. References are written as in a manifest, with `./name` for
a target in the same package. `dependencies` maps other roles to lists. Every
attribute that a resolver sets must be declared in the kind's schema. A workspace
holds at most 100,000 targets.

### Give each dependent its own target

When every target depends on one owner, each waits for everything the owner resolved.
`dependents` points a dependent at an emitted target that holds only its share:

```starlark
"dependents": [
    {"attr": "package", "kinds": ["ecosystem_test"], "targets": {"app": "./app-test-deps"}},
    {"attr": "package", "targets": {"app": "./app-deps"}},
],
```

Struo reads the attribute `attr` of each target that depends on the owner and looks its
value up in `targets`. `kinds` limits an entry to those target kinds. The first entry
that matches wins, and a target that matches none keeps its dependency on the owner. The
manifest does not change, and targets the owner emitted are left alone. The selected
target gets the owner's `visibility`. Set `_affected_deps` on it to the owner, so a
change to the owner's inputs still selects the dependent's tests.

A deferred graph callback cannot return `dependents`; the resolver returns it and
promises the targets it names.

### Attributes Struo reads

A resolver can set these on its owner or on the targets it emits. Declare each one
with `configurable = False`.

| Attribute | Type | Effect |
| --- | --- | --- |
| `_default_test_roots` | `list<string>` | On the owner: tests that `struo test` runs without a target, so tests of dependencies stay out. A changed file that only the owner covers selects them |
| `_workspace_test_inputs` | `list<string>` | On the owner: package-relative globs. A matching change selects all of `_default_test_roots` |
| `_default_build` | `bool` | `False` leaves the target out of `struo build` without a target. It still builds by name, with `--all`, or as a dependency |
| `_display_name` | `string` | On the owner: the name shown in run reports |
| `srcs_respect_gitignore` | `bool` | `struo query graph-fingerprint` skips untracked sources that a `.gitignore` in the workspace matches |
| `srcs_ignore_exceptions` | `list<string>` | Workspace-relative globs of ignored files to keep in the fingerprint |

These decide which changed files select a target's tests in
`struo query affected-tests`:

| Attribute | Type | Effect |
| --- | --- | --- |
| `_affected_srcs` | `list<string>` | Package-relative globs that count instead of `srcs`, minus `srcs_exclude` |
| `_affected_mentions` | `list<string>` | Globs of files to search. A path in `srcs` that `_affected_srcs` leaves out selects the tests when one of these files names it or its directory |
| `_affected_mentions_exclude` | `list<string>` | Globs to leave out of that search |
| `_affected_extra_srcs` | `map<string, list<string>>` | `include` and `exclude` globs of additional inputs, also for deleted files |
| `_affected_deps` | `list<string>` | Targets whose changes select this target's tests, without building them. Followed through `deps` and further `_affected_deps` |

Set `_affected_srcs` when `srcs` covers a whole directory but only some files can
change the tests. An owner may set `_affected_srcs = ["**/*"]` to say that a file no
emitted target covers, such as a README, changes no tests. It then selects nothing
for its own files and leaves files outside its `srcs` to other targets. A searched
file can name a path relative to the workspace, to the directory where the glob
starts, or to a directory above that one.

To compute the answer in code, declare `verb("affected-inputs", [])` and return
`affected_inputs`, `affected_input_patterns` or `{}`. This replaces what the
`metadata` verb says about affected tests, and declares no actions.

### Resolvers can report selected dependencies

An infrastructure provider that supports it can list the packages a build uses.
Report them on the targets you emit, with `_dependency_inventory`, a
`map<string, string>`, or `_dependency_inventories`, a
`list<map<string, string>>`, when one target uses several packages. A target can
have both.

```starlark
"attrs": {
    "_dependency_inventory": {
        "resolver_id": content_sha256("acme.v1\n" + ctx["label"]["id"]),
        "resolver_family": "acme.v1",
        "namespace": "acme",
        "name": "left-pad",
        "version": "1.3.0",
        "source_id": content_sha256("acme.source.v1\nhttps://registry.example.com"),
    },
}
```

| Field | Value |
| --- | --- |
| `resolver_id` | Required. SHA-256, as 64 hexadecimal characters, that identifies the resolver instance |
| `resolver_family` | Required. Versioned name of the reporting rules, at most 128 bytes |
| `complete` | `"false"` when you cannot list everything. Leave it out or use `"true"` otherwise. Any other value counts as incomplete |
| `namespace`, `name` | Name of the package. Both are nonempty for a package. Leave `name` out to say only that the resolver ran and found none |
| `version` | Exact version, or `""` |
| `source_id` | SHA-256 of a versioned description of the source, without credentials |
| `revision` | Optional source revision |
| `osv_ecosystem`, `osv_name`, `osv_version` | The package's name in the public [OSV](https://osv.dev/) database. Set all three, and only when you have checked that the package comes from that source |
| `license_declaration`, `license_provenance` | The license exactly as the package states it, and where, such as `Cargo.toml#package.license`. Set both |

All values are strings of at most 1,024 UTF-8 bytes without control characters, and
a record has at most 16 fields. Never put addresses, credentials or local paths in a
record. An invalid or conflicting record makes the report incomplete. Invalid
license fields are left out, and the package stays.

Struo reads the records of targets that the selected target reaches through its
dependencies. They do not change cache keys. A target without a record does not
prove that it has no dependencies.

### Explicit source publication

A target can propose changes to source files, such as a new lockfile. A build writes
the proposal as an output, and someone applies it:

```sh
struo edit sources --file proposal.json --outputs .struo/out/update --check
struo edit sources --file proposal.json --outputs .struo/out/update
```

`--check` validates without writing. Builds, queries and restored caches never
change source files. Write the proposal with `write_path` and `json_encode`:

```json
{
  "reads": [{"path": "manifest.json", "expected": {"kind": "sha256", "digest": "<raw-byte SHA-256>"}}],
  "directories": [{"path": "", "entries": ["manifest.json", "native.lock"], "exclude": [".struo"]}],
  "guards": [
    {"kind": "file", "root": "/absolute/config", "read": {"path": "settings", "expected": {"kind": "absent"}}},
    {"kind": "directory", "root": "/absolute/config", "directory": {"path": "", "entries": [], "exclude": []}},
    {"kind": "environment", "name": "RESOLUTION_POLICY", "expected": {"kind": "sha256", "digest": "<raw-value SHA-256>"}}
  ],
  "updates": [{
    "destination": "native.lock",
    "expected": {"kind": "sha256", "digest": "<original raw-byte SHA-256>"},
    "change": {"kind": "output", "path": "proposed.lock", "digest": "<proposed raw-byte BLAKE3>"}
  }]
}
```

| Key | Meaning |
| --- | --- |
| `updates` | Required. Files to write, with a `path` relative to `--outputs`, or to remove with `"change": {"kind": "delete"}` |
| `reads` | Workspace files that must still have the same content |
| `directories` | Directories that must still have the same names, sorted and not recursive |
| `guards` | Files and directories outside the workspace, which are only read, and environment variables. Each `root` is a canonical absolute directory |

`expected` is `{"kind": "sha256", "digest": ...}` or `{"kind": "absent"}`. An unset
variable differs from an empty one. A read of an existing file and a directory guard
may add `mode`, the permission bits from `host_file_mode` or `host_path_mode`, from 0
to 4095. Two different guards for the same path are rejected.

Take every expectation from the data your resolver used. Hash the original text with
`content_digest(ctx["files"][path], "sha256")` before you change it, use
`ctx["configuration_preimages"]` for manifests, and `host_env_snapshot` for
variables. A digest read later cannot show what the resolver saw.

Struo checks every expectation and output before it writes. Stop other programs that
write these files first, because a reader can see some files changed and others not.
After an interruption, run `struo edit recover-sources`, which does not overwrite
files that someone else changed. Symbolic links, hard-linked destinations, missing
parent directories and a destination on another file system fail. The JSON may have
512 KiB, and this needs Linux or macOS.

### Pin dependencies with `struo lock`

Set `lock = "crates"` on `target_kind`, with your ecosystem's directory name, when
the resolver can pin its project's dependencies. `struo lock` then calls the
resolver with a request, and the resolver returns or promises one
[`lock_proposal`](/reference/prelude/lock_proposal) target as a root. Struo writes
that target's `files` to `struo.lock/<ecosystem>/<package>/` and removes files it
no longer lists.

With `lock_per_target = True`, a target may only write `<its name>.toml`, and
`struo lock --update` also accepts the target's name.

| Function | Returns |
| --- | --- |
| `struo_lock_request(ctx)` | `None` while building. During `struo lock`, `update` and `refresh`. `update` lists the packages to move as `name` or `name@version`, or `"*"` for all. `refresh` is an identity that makes registry observations new |
| `struo_lock_read(ctx, ecosystem, name = None)` | The tables of every pinned package by package name, or only those of `name`. `None` without pins |
| `struo_lock_files(entries)` | File contents by file name, from a list of `(package, table, fields)` |
| `struo_lock_stale(ctx, ecosystem, message)` | Doesn't return. Stops with `lock.stale` |

In `struo_lock_files`, name a table by its version, or `member` for a package of
the workspace itself. The fields are `source` and `sha256`, which are strings, and
`uses`, a list of strings. A resolver can record several acceptable SHA-256
digests in `hashes` and the condition that selects a version in `marker`. For
example, [`python_dependencies`](/reference/prelude/python_dependencies) uses
these fields for distribution hashes and Python environment markers.
A version whose files differ by platform has `platforms`
instead: a dictionary by platform name with `asset`, `url`, `sha256`,
`strip_components` and `executables`. While building, a resolver must use only these pins, and
call `struo_lock_stale` when they don't satisfy the manifests.

## Native Project Discovery Contract

For example, the built-in [pub workspace](/reference/prelude/pub_workspace)
recognizes `pubspec.yaml`. During `struo lock` it selects versions from pub.dev
metadata and emits one proposal for `struo.lock/pub/`. `sdk_version` overrides
the automatic `dart-sdk.toml` pin. The `dart_sdk` provider field carries the
expected SDK version, or an empty string for an unpinned SDK. Each generated metadata
target carries the request identity in `_refresh` and the package name in
`_registry` (empty for the latest stable SDK version). During builds,
`_local` holds local dependency paths. If discovery skips a malformed project,
`_problem` explains why an explicit build of the workspace fails.
The resolver connects the package checks, binaries
and test suites to one [locked dependency set](/reference/prelude/pub_dependencies).
That provider supplies `pub_cache`, the staged cache location, `pub_inputs`,
the verified source directories and checksum files consumers declare as inputs,
and `pub_lock`, the private lockfile contents when Struo supplies the pins.

`native_project(...)` recognizes a project by its own files, so people do not need a
`struo.star`. For example, `pyproject.toml` creates a [`python_dependencies`](/reference/prelude/python_dependencies)
seed whose resolver expands local extras and adds a test suite for an active
pytest requirement or explicit unittest commands in `tox.ini`. Pytest collects
tests using its own configuration. Struo runs each unittest command in a separate
interpreter with its discovery arguments, even when pytest is active. Mixed
suites prefix unittest case names with `unittest::` for exact selection.
Each runner gets its own staged project and temporary home directory with
locked console scripts on `PATH`.
Requirements can also come from test requirements files and unconditional
`[testenv]` dependencies. By default pytest skips Git submodules during
collection but can still read their fixtures.
Generated suites track project data files as well as Python sources, apply
`.gitignore` only to untracked files, preserve file symlinks between staged inputs and use the locked
build backend when declared.
Explicit `pytest_test` targets also track pytest configuration and `conftest.py`
in each source directory and its ancestors up to the workspace root.
Struo looks in the workspace root, and in the directories that
[`workspace(projects = [...])`](/reference/manifest#native-projects) names. Each match creates one target, the seed, whose resolver adds the
rest:

```starlark
native = native_project(
    name = "native",
    target_kind = "native_workspace",
    target_name = "native",
    docs = "Recognizes a native integration.",
    markers = ["project.native"],
    inputs = ["project.lock", "config/**/*"],
    exclude = ["build"],
    input_exclude = ["build", ".git"],
    manifests = ["project.native", "project.lock", "**/module.native"],
    on_match = "stop",
    requires_tools = ["native-tool"],
)
```

What to match:

| Option | Default | Meaning |
| --- | --- | --- |
| `target_kind` | | Kind of the seed. An unknown kind fails schema loading |
| `markers` | | Files that must all exist in one directory. A segment may hold one `*`, which matches at least one character |
| `marker_exclude` | `[]` | File name patterns that the first marker never matches |
| `primary_json_pointer` | `""` | An RFC 6901 pointer that must lead to a value that is not null in the first marker, a JSON file of at most 1 MiB |
| `target_name` | `None` | Name of the seed |
| `on_match` | `"descend"` | `"stop"` keeps the outermost match, `"descend"` finds nested file markers, and `"all"` finds every matching directory, including markers with a directory such as `*.xcodeproj/project.pbxproj` |
| `max_depth` | `16` | How deep to search |
| `exclude` | `[]` | Directory names to skip while searching |
| `requires_tools` | `[]` | Tools the seed's resolver runs |
| `name`, `docs` | `None`, `""` | Name and description of the integration |

With `on_match = "descend"` and a first marker that is one file name with a `*`, the
`*` in `target_name` becomes the matched text, and each file gets its own seed.
`markers = ["project.*"]` and `target_name = "*_app"` create `web_app` for
`project.web`.

What the resolver reads:

| Option | Default | Meaning |
| --- | --- | --- |
| `inputs` | `[]` | More globs for the seed's resolver inputs. Markers are always included |
| `input_exclude` | `[]` | Directory names that never hold an input, such as build output and `.git`. Skipping them makes large workspaces load faster. Do not list a directory of vendored packages whose manifests you read |

Which project owns which files:

| Option | Default | Meaning |
| --- | --- | --- |
| `claimed_by` | `[]` | Kinds that already describe the project. A target of such a kind whose sources or resolver inputs cover the first marker prevents the seed. Its `exclude_srcs` patterns do not count as covered |
| `package_claimed_by` | `[]` | Kinds that prevent the seed in their own package, whatever they cover |
| `owns_descendants` | `False` | Other native projects beside or below a match get no seed |
| `owned_descendant_dirs` | `[]` | The same, for these package-relative directories only |
| `workspace_markers` | `[]` | Paths such as `.git` that mark the enclosing workspace; see below |
| `members` | `[]` | Globs of directories below a match that hold more projects of this kind, such as `["apps/*"]`. Struo looks in them without `workspace(projects = [...])` |
| `enclosing_on_demand` | `False` | A command in a nested project can use targets of the enclosing projects of the same family. They load only when a dependency needs them and add no default tests |

A target in a manifest whose kind has a resolver also prevents seeds for markers it
covers, without being listed. Seeds that claim each other in a circle are rejected.

`workspace_markers` lets `struo build`, `struo test`, `struo run` and `struo lint`
work inside a project without a `struo.star`. Struo uses the nearest directory above
that contains one of the paths as the workspace, and only this kind of project below
the current directory gets seeds. A `struo.star` takes priority.

What `struo query graph-repro` exports when someone reports a problem:

| Option | Default | Meaning |
| --- | --- | --- |
| `manifests` | `markers` | Globs of files to copy. Every other file is exported empty. List all files the resolver needs, and none with source code or secrets |
| `export_roots` | `[]` | Directories to export even inside an `input_exclude` directory. Links are not followed |
| `export_workspace` | `False` | Start from the workspace instead of the package |
| `export_manifest_filter` | `None` | Public function that shortens manifests which may hold secrets or source code |
| `export_filtered_manifests` | `[]` | Globs of the manifests to filter. `[]` filters all of them |

The filter is called with a path, its text, the list of exported markers and `None`,
and returns the text to export. If it returns `None`, it is called again after the
other files, with a dictionary of the exported text as the last argument. Returning
`None` again leaves the file empty. Links are handled in that second pass, with
`None` as the text of a link that leaves the workspace. On Unix, a last call passes a
list of link paths instead of one path. Return those that should become harmless
relative links.

Discovery reads file names and runs no tools. It fails when the matches need more
than 16 MiB; exclude directories in the workspace settings, or use
`on_match = "stop"`. Targets in a manifest replace seeds only in their own package.
A tool that `struo lock` pins, such as a `github_release`, can't replace a seed by
having its name; loading fails with `tool_hides_project`.
Struo never writes seeds to `struo.star`. See the result with:

```sh
struo query workspace
struo query targets
```

### Choosing an entry point

A directory can hold several entry points, such as a workspace file beside its
projects. `native_entry_point(ctx, kind, attribute, preferences)` picks one:

```starlark
def _native_workspace_resolver(ctx):
    entry = ctx["attr"].get("entry") or native_entry_point(
        ctx,
        "native_workspace",
        "entry",
        [
            "*.suite/suite.manifest",
            ["*.proj/build.manifest", "*.proj/build.v2.manifest"],
        ],
    )
    if not entry:
        fail(ctx["label"]["id"] + ": no native entry point found")
    ...
```

`preferences` lists patterns in order. An item can be a list of equal patterns. They
match only at the top of the package. The function returns the workspace-relative
path of the top-level file or directory that the first matching item found, or `None`.

If an item finds several, the seed reports `native_entry_point_ambiguous` for
`attribute`, with the exact target to declare for each choice. Other seeds still
load.

## Deferred graph discovery (experimental)

Use a deferred graph when the targets depend on something a build must fetch first,
such as package metadata. A resolver promises targets, and a callback defines them
after the fetch:

```starlark
def _resolver(ctx):
    return {
        "targets": [{
            "name": "package-metadata",
            "kind": "package_metadata",
            "attrs": {"url": ctx["attr"]["registry"]},
        }],
        "roots": ["package"],
        "deferred": [defer_graph(
            key = "discover-package",
            after = ["./package-metadata"],
            implementation = "expand_package",
            promises = {"package": "package_library"},
            args = {"selected_version": "1.2.3"},
            read = {"./package-metadata": ["manifest.json"]},
        )],
    }

def expand_package(ctx):
    producer = ctx["after"][0]
    files = ctx["inputs"][producer][0]["files"]
    manifest = json_decode(files["manifest.json"])
    return {
        "targets": [{
            "name": "package",
            "kind": "package_library",
            "attrs": {"version": ctx["args"]["selected_version"], "hash": manifest["hash"]},
        }],
        "deferred": [],
    }
```

`defer_graph` takes named options and returns a value for `deferred`:

| Option | Default | Meaning |
| --- | --- | --- |
| `key` | | Name of the request. The callback runs once per key |
| `after` | | References to the targets to build first |
| `after_any` | `False` | Call back when one of `after` is done. `after` must not be empty |
| `fallback` | `None` | Name of a callback to run with the original `args`, empty `after` and no inputs if a producer fails or the callback cannot evaluate the batch. Requires nonempty `after` and `after_any = False`. A failed producer still fails the build if another target needs it or the fallback requests it. |
| `implementation` | | Name of a public function |
| `promises` | | Local target names mapped to their kinds |
| `args` | `None` | JSON data for the callback, copied when `defer_graph` is called |
| `read` | `None` | For each target in `after`, globs of the output files to read |
| `read_if_contains` | `None` | Map output-relative globs to lists of case-sensitive substrings. For each matching glob, a file selected by `read` must contain at least one listed substring or its text becomes `""`. |
| `follow_directory_links` | `False` | List files under directory links by their linked paths. Struo rejects cycles and links outside the producer output. Linked paths count toward the same inventory limits. |
| `build_deps` | `None` | Promised names mapped to references that the target will need. They build early and do not delay the callback |
| `selectors` | `None` | Target-name prefixes mapped to promises; see below |

Only requests that the command needs run, and targets that do not depend on one build
meanwhile.

### The deferred callback

| Field | Value |
| --- | --- |
| `ctx["args"]` | The `args` of the request |
| `ctx["after"]` | All references in `after`, in full form without `./`. Use these as keys below |
| `ctx["label"]`, `ctx["configuration"]`, `ctx["execution"]` | As in a resolver, for the owner |
| `ctx["inputs"]` | For each finished target, a sorted list of outputs with `output`, `kind` (`"file"` or `"tree"`), `entries` and `files` |
| `ctx["outputs"]`, `ctx["digests"]` | Output paths and digests of the finished targets |

`entries` lists all file paths in the output, and `files` holds the text of those
that `read` matches. Names are relative to the output, and a single file uses its
own name. Empty directories are not listed. Links that leave the output fail.

For example, `read_if_contains = {"*.txt": ["include", "require"]}` keeps the
full text of matching files that contain either word and leaves other file types
alone. Struo scans one file at a time. The 16 MiB per-file limit still applies.
Only retained text counts toward the 64 MiB limit shared with `args`.

The callback returns `{"targets": [...], "deferred": [...]}`. It cannot declare
actions, run commands, or change the owner's roots or attributes. When it needs more
data, it returns a target that fetches it and a request with a new key that promises
the same names. Two different requests with the same key fail.

With `after_any = True`, `ctx["inputs"]`, `ctx["outputs"]` and `ctx["digests"]` cover
the finished targets only. Pass unfinished promises on in a new request whose
`after` holds the rest. The order in which targets finish must not change the
result, so publish a definition only when nothing can change it. Struo does not
choose versions for you.

Rules for `build_deps`: name targets or promises that exist, and only ones you are
sure to need. Each later request must repeat them, and the final definition must have
them as dependencies.

`selectors` lets someone build a target whose name is not known yet. With
`{"generated_": "./ready"}`, asking for `generated_parser` first completes the
promise `ready`, which must have published the target by then. Prefixes and promises
are single name segments of at most 1,024 bytes. A request holds 64 of them, 16 KiB in
total, and a workspace 1,024. Two owners cannot claim overlapping prefixes. Queries
never start this.

| Per callback | At most |
| --- | --- |
| Text of one file | 16 MiB |
| Text of all files, and `args` | 64 MiB |
| File paths | 100,000 entries and 16 MiB |

`args` counts its text and keys plus 512 bytes for each JSON value. A build runs at
most 1,024 callbacks that saw all of `after` and 1,024 that saw a part. After that,
`after_any` requests wait for all their targets.

### Queries and deferred graphs

A build saves the finished graph. `struo query` and affected-test selection use it
while everything it was built from is unchanged, and never run actions. Before the
first build, or after a change, they report `deferred_graph_incomplete`.

They also report it when Struo cannot check what the graph was built from. That
happens when a target that feeds a callback uses `cacheable = False` or
`inherit_parent_env = True`, caches stdout at the original workspace path,
or when a resolver runs `host_command`. A
[read-only command](#read-only-commands) whose reads Struo records avoids this.

Checkouts that use the same cache directory share finished graphs. A target that
feeds a callback must therefore write the same output for the same inputs.

Use [`fetch_response`](#look-up-changing-data) for metadata, so that people decide
when to look again.

## Helpers from built-in kinds

Built-in kinds export functions that select versions and write lockfiles. They read
only their arguments and never change source files. Name one in your module to use
it. They are experimental.

| Function | Returns |
| --- | --- |
| `gradle_lockfile_encode(previous, updates)` | Lock text. `previous` is the existing text or `None`. `updates` maps a configuration to its coordinates, to `[]` when it is empty, or to `None` to remove it. Returns `None` when no configuration is left. Conflicting versions fail |
| `gradle_verification_metadata_encode(previous, additions)` | Verification metadata with added SHA-256 values, by coordinate and file name. A different existing value fails |
| `zig_update_manifest(source, edits)` | New `build.zig.zon` text. `edits` maps an alias to `url`, `hash`, `path` and `lazy`, or to `None` to remove it. A new `url` needs a `hash`. `path` replaces `url` and `hash`. Comments and unknown fields stay |
| `mix_resolve`, `mix_version_matches`, `mix_encode_lock` | See [`mix_dependencies`](/reference/prelude/mix_dependencies#experimental-prelude-owned-hex-selection) |

```starlark
proposed = gradle_lockfile_encode(None, {"compileClasspath": ["org.example:library:1.2.0"]})
```

### JavaScript resolution callbacks

Each function does one round of version selection for a package manager:

| Function | Lockfile |
| --- | --- |
| `javascript_resolve_pnpm(manifests, metadata, lock = None)` | pnpm, version 9 |
| `javascript_resolve_npm(manifests, metadata, lock = None, active_members = None, node_version = "")` | npm, version 3 |
| `javascript_resolve_yarn_classic(manifests, metadata, lock = "", active_members = None)` | Yarn Classic. `lock` is text |
| `javascript_resolve_bun(manifests, metadata, lock = None, active_members = None, registries = None)` | Bun text lockfile |
| `javascript_resolve_berry(manifests, metadata, lock = None, active_members = None, registries = None)` | Yarn Berry |

| Argument | Value |
| --- | --- |
| `manifests` | Decoded `package.json` objects by member directory, with `""` for the root |
| `metadata` | Decoded registry responses by package name, with `versions` and `dist-tags` |
| `lock` | The previous lockfile, decoded |
| `active_members` | Members to resolve. Other members are skipped unless one of these links to them |
| `registries` | Registry addresses by scope, with `""` for the default |
| `node_version` | Required when the metadata has Node.js version requirements |

The result has a `status`:

| `status` | Other fields |
| --- | --- |
| `metadata` | `packages`: names whose registry response you must add before the next call |
| `conflict` | `code` and `message`: a version conflict or a feature that is not supported |
| `resolved` | The selection. pnpm returns `lock` and `lockfile`, npm and Bun add `members`, and Yarn Berry returns `entries`, `archives` and `members`. Yarn Classic returns its entries, metadata, members and lock text |

```starlark
round = javascript_resolve_pnpm(manifests, metadata)
if round["status"] == "metadata":
    missing = round["packages"]
```

`javascript_select_version(metadata, spec, locked = "")` picks one version as pnpm
does: a locked version that still matches, then a matching `latest`, then the highest
matching release that is not deprecated. The other package managers have their own
rules, so use their functions.

`javascript_resolve_registry_round` is a ready-made
[deferred callback](#the-deferred-callback) that repeats these rounds. The
[`javascript_dependencies`](/reference/prelude/javascript_dependencies) kind uses it
when `resolution = "update"`.

### Swift package selection callbacks

These functions select Swift package versions and turn the result into targets:

| Function | Use |
| --- | --- |
| `swift_package_resolution_round(ctx)` | A [deferred callback](#the-deferred-callback). It returns `swift_package_metadata` targets to fetch until the selection is complete |
| `swift_package_lower_selected_graph(ctx)` | A deferred callback that defines the targets of one package from a finished selection |
| `swift_package_selected_target_name(identity, name, target_prefix = "SwiftPackage")` | The name to promise for a package's target |
| `swift_package_xcode_roots(objects, project, project_path = "")` | The package requirements of one decoded Xcode project. Supports exact versions, ranges, next major or minor, branches, revisions and local paths |

`swift_package_resolution_round` reads these `args`:

| Argument | Value |
| --- | --- |
| `roots`, `packages`, `pins` | The requirements, the known packages and the locked versions |
| `selection_name` | Name of the target that writes `selection.json`, and `Package.resolved` when needed |
| `tools_version` | Swift tools version of the root package, which selects the lockfile format |
| `current_tools_version` | Version of the running toolchain, which selects version-specific Git tags |
| `swift`, `toolchain_identity` | The compiler and its identity |
| `previous_lock`, `origin_hash`, `mirrors` | Values to keep from the existing lockfile and settings |

Struo can batch exact root requirements that match the locked Git version and
revision. Swift package workspaces can also evaluate matching range pins in
parallel. The solver still applies each dependency's constraints in order.
If a batch fails, including when its combined inputs exceed the graph limits,
Struo retries one pin at a time. `swift_package_metadata(speculative = True)` limits a
manifest command in that batch to one minute. Serial retries have no such limit.

For a remote Git dependency pinned to a commit, Struo can reuse the Swift tools
version and the result of `swift package dump-package` across builds. Only
`Package.swift` files that declare a package with literals and recognized
`PackageDescription` members qualify for manifest reuse. Struo reruns manifests
that read files or environment variables, use alternate Swift versions, or come
from local packages during workspace resolution. A custom `swift` executable
also disables workspace reuse. Direct `swift_package_metadata` declarations
that supply a revision must identify the evaluator in `toolchain_identity`.
The cache distinguishes the source, revision, toolchain, host platform,
environment and SwiftPM configuration.

On macOS, a `swift_package_workspace` with `Package.resolved` and Xcode's
default Swift compiler can look up SDK and tool paths once during resolution.
Struo runs `xcrun` under the selected developer directory using Xcode's bundled
Python and passes the result to `swift_package_metadata` as `_xcrun_lookups`.
Each manifest gets a private copy. Concurrent builds never exchange lookup
files. If `xcrun` produces no database, SwiftPM performs its own lookups.

`swift_package_lower_selected_graph` reads the finished `selection`, the package's
`identity`, its `sources`, and optional `attrs` and `target_prefix`. The two built-in
kinds that use these functions,
[`swift_package_workspace`](/reference/prelude/swift_package_workspace) and
[`xcode_workspace`](/reference/prelude/xcode_workspace), suit most projects.

Like SwiftPM, Struo suppresses Swift compiler warnings in dependencies fetched
from Git or a package registry, including macros. A local Git repository pinned
to a revision counts as a Git dependency. The root package and dependencies
declared with `.package(path:)` keep their own warning settings.

For Swift package targets in batch mode, Struo defaults to one compiler job per
ten Swift source files, rounded up, with a maximum of eight. An explicit `-j`
setting takes precedence. The default depends on the sources rather than the
machine's core count, so it stays the same across cache clients. Struo reserves
CPU slots for those jobs and estimates memory separately for each library, so
independent libraries can compile together when the build budget allows.

### JavaScript workspace builds

[`pnpm_workspace`](/reference/prelude/pnpm_workspace) runs the `build` and `test`
scripts of a pnpm workspace. Name the files each build writes, and the builds that a
test reads:

```starlark
pnpm_workspace(
    name = "pnpm",
    build_outputs = {"library": ["packages/library/dist"]},
    test_builds = {"app": ["library__build"]},
)
```

Paths are relative to the workspace root, and keys are package names.

A kind that runs scripts in an installed workspace asks for the
`javascript_dependency_set` provider:

| Field | Value |
| --- | --- |
| `javascript_root` | The installation directory. Copy it before you run scripts, because they may write to it |
| `javascript_source_root` | The package's own directory in the workspace, or `""` for the root |
| `javascript_sources` | Workspace files to place over the installation at the same relative paths, and to declare as inputs |
| `javascript_workspace_bins` | Files to make executable in your copy |
| `javascript_tools` | The package manager: `name`, `executable`, `version` when known, and `identity` for `toolchain_identity` |

In `javascript_tools`, a nonempty `staged_launcher` is the program's path inside the
installation, so run it from your copy. `ignore_workspace` is true when pnpm must not
look for a workspace above the directory.
[`javascript_build`](/reference/prelude/javascript_build) does all this and suits most
builds. It returns its outputs as `products`.

### Go requirement previews

[`go_module_resolution`](/reference/prelude/go_module_resolution) shows what an
update of `go.mod` and `go.sum` would change:

```starlark
go_module_resolution(
    name = "resolve",
    srcs = ["go.mod", "go.sum"],
    propose_updates = True,
)
```

Building it writes the new files to a `proposed` directory in the target's output,
with a `transaction.json` beside it. Your files do not change. Validate the proposal,
then apply it by running the command again without `--check`:

```sh
struo edit sources --file <transaction.json> --outputs <result-directory> --check
```

If a file changed since the build, the whole proposal is refused. A kind of your own
can offer the same with a [source update](#explicit-source-publication).

## Script-backed Test Target Kinds

A test kind runs any test tool and writes its results in one JSON format, so
`struo test` can report, select and split them. `struo query module-contract` returns
a complete `test_starter`, a matching `test_target_starter`, and a
`normalized_test_result_example`.

Declare the provider and the verb:

```starlark
providers = ["struo_test_info"]
verbs = [verb("test", ["default", "test_results", "logs"])]
```

When `ctx["verb"]` is `test`, declare the action that runs the tests. Return
`test_info` for every verb:

```starlark
{
    "schema": "struo.test_info.v1",
    "target": ctx["label"]["id"],
    "runner": {
        "type": "scripted",
        "display_name": "Script-backed test",
        "metadata": {},
    },
    "command": {"argv": argv, "env": {}, "cwd": "."},
    "outputs": {
        "results": results,
        "logs": [log],
        "native_results": [],
        "coverage": [],
    },
    "listing": {"supported": True, "strategy": "normalized_results"},
    "filtering": {"case_filtering": "runner_args"},
    "sharding": {"supported": True, "granularity": "file"},
    "retries": {"supported": False, "default_attempts": 1},
    "execution": {
        "cacheable": True,
        "timeout_ms": None,
        "run_from_workspace_root": True,
    },
    "labels": [],
    "metadata": {},
}
```

| Field | Declare |
| --- | --- |
| `filtering.case_filtering` | `"runner_args"` only when you pass every entry of `ctx["test"]["filters"]` to the tool exactly. Otherwise `"unsupported"` |
| `sharding.supported` | `True` only with exact filtering and separate output directories |
| `sharding.granularity` | `"file"` groups cases with the same `file` value, `"case"` makes one batch per case, and `"target"` keeps the target whole |

The target can also return `test_discovery_inputs`, a list of workspace-relative files
that can change which tests exist. Struo runs the whole target again before it splits
work when one changed. Without the field, all of `affected_inputs` count.

### Write the results

Write results, logs and other files below `_test_output_dir(ctx)`. It returns a
separate directory when `ctx["test"]["batch_id"]` is set, so batches do not overwrite
each other:

```json
{
  "schema": "struo.test_results.v1",
  "target": "tests/example",
  "runner": {"type": "scripted", "metadata": {}},
  "status": "passed",
  "summary": {
    "total": 1,
    "passed": 1,
    "failed": 0,
    "skipped": 0,
    "flaky": 0
  },
  "cases": [{
    "id": "tests/example::case-name",
    "name": "case-name",
    "suite": "tests/example",
    "status": "passed",
    "attempts": [{"status": "passed"}],
    "runner_metadata": {}
  }],
  "artifacts": {"logs": ["<declared-log>"], "native_results": []}
}
```

- A case's `id` is the target, `::` and a stable name. Parameterized cases need
  different names.
- When `ctx["test"]["filters"]` is not empty, report exactly those cases, each once,
  with a matching `summary.total`. Put setup errors in `runner.metadata` or
  `artifacts`, not in extra cases.
- When tests fail or the tool stops early, exit with a nonzero code and write a failed
  result if you can. Never report a crash as a pass. A nonzero exit always fails the
  target.
- A runner that only runs the whole target may leave the results out. It cannot then
  offer exact selection.
- Set `selection_supported` to `false` in the results when the cases you found cannot
  be selected one by one, for example because names repeat. Struo then runs the target
  as a whole. `true` adds nothing that `test_info` does not declare.

Struo checks the record before it accepts a batch. A malformed one fails the batch.

### Fresh Inventory and Coverage Selection

To list tests without running them, declare
`verb("test-discovery", ["test_inventory"])` and return `test_inventory`, the
workspace-relative path of this file:

```json
{"schema":"struo.test_inventory.v1","target":"tests","units":["opaque-unit-id"]}
```

The identifiers are unique and equal the case identifiers in the results. Collect
them from the test tool, not from an earlier report. Set `cacheable = False` when the
list depends on something you cannot declare. If collection fails, fail the action.

To let Struo select tests by the code they ran, also return `coverage_selection`:

```starlark
"coverage_selection": {
    "inputs": test_and_configuration_paths,
    "tool": collector_name,
    "tool_version": collector_version,
    "platform": platform,
    "configuration": collector_configuration,
    "test_sources": test_file_paths,  # optional
    "suite_separator": "::",           # optional
    "tracked_inputs": workspace_files, # optional
}
```

| Field | Meaning |
| --- | --- |
| `inputs` | Test sources, test data and configuration. A change starts a new history. Leave product sources out |
| `tool`, `tool_version`, `platform`, `configuration` | What measured the coverage. Include environment values that matter |
| `test_sources` | The target's test files. A change selects only the tests that ran the file. Report such a file with `is_test`, its hit lines and its `executable_lines` count |
| `suite_separator` | Splits a case name into suite and name at its last occurrence, for reports. Set the same value in `runner.metadata.suite_separator` |
| `tracked_inputs` | Files outside the target that can affect any test, such as a lockfile. They do not have to exist |

Measure each test alone, and report its own `coverage_evidence` and all measured
files in `coverage.files`. Never split the coverage of a whole suite among its tests.
If the tool can only run a group, use the group as one unit in the inventory,
the selection and the results.

`merge_test_coverage(target, inventory, results, output, *, partial = False)`
combines the files into one. `inventory` is the file above and `results` lists one
result file per test, with each test exactly once. The action is never cached.

- The evidence is complete when every test passed, and all used the same tool and
  measured the same files and lines. A skipped test makes it incomplete, and a failed
  test stays failed.
- Set `partial = True` for a selected run. It cannot replace the saved history.
- All input files together may have 16 MiB and must be in the workspace.

### Portable test runs

`struo query` can export a test plan that other workers run. To let a plan work where
tools are installed elsewhere, return `portable_test_configuration`:

```starlark
"portable_test_configuration": _portable_test_configuration(
    ctx,
    ["python"],
    {"python": python_version},
    env,
)
```

The arguments are the attributes that only say where a tool is, the tools' versions,
and the resolved environment, including inherited values. Every other attribute and
the source patterns are added. Do not leave out an attribute that changes behavior,
and declare test programs from the workspace as inputs. Without this field, a plan is
valid only for the exact same target and settings. See
[Replay saved plans](/guide/graph/test-sharding#replay-saved-plans-on-ci-workers).

## Lint Target Kinds

A lint kind runs an analyzer and reports in the
[Static Analysis Results Interchange Format](https://docs.oasis-open.org/sarif/sarif/v2.1.0/sarif-v2.1.0.html):

```starlark
providers = ["struo_lint_info"]
verbs = [verb("lint", ["default", "lint_results"])]
```

Return a `lint_info` record. Struo requires two fields: `outputs.sarif` names the report
your actions write, and `outputs.results` the file where Struo writes its own results.
You can also set `schema`, `target`, `analyzer`, `command`, `scope`, `execution`,
`metadata`, and `outputs.native_results` for any reports in the tool's own format. Add the exit code that
means "found problems" to `success_exit_codes`, so the report is kept.

List the checked files, relative to the workspace, in `scope["requested"]`. When a cached
report holds absolute paths from another computer, Struo uses this list to name your
files.

`struo query module-contract` returns a `lint_starter`, `lint_target_starter`,
`lint_adapter_starter` and `normalized_lint_result_example`.
[Custom lint target kinds](/reference/modules/linting) walks through a complete kind.

## System dependencies

Declare system tools and libraries as targets in the same graph as your project
and its external packages. Each target that needs a system dependency declares
an edge to it. Struo can then build or restore that dependency independently.

Use `system_dependency` with `attrs.package` to select a built-in pin. Run
`struo query schema system_dependency` for the supported names. Struo ships
the checksum with each versioned name. No local Nix installation, metadata
file, or registry lookup is required. For example:

```starlark
system_dependency(name = "suffixes", package = "publicsuffix-list-2024-10-25")
```

The `rust` and `rust-1.82.0` packages provide a workspace toolchain instead
of an `artifact_root`. Set `attrs.toolchain` on a root `cargo_workspace` to
the name of the root `system_dependency` target. `rust` reads the root
`rust-toolchain.toml`. Both names require channel `1.82.0` if that file
exists, with no extra targets or components and only the minimal profile.

From the workspace root, `struo build`, `struo run` and `struo test` prepare
the compiler when they need to resolve the Cargo workspace. A target that
Struo can resolve independently can still build locally or remotely without
downloading Rust. Scripts can use their own system dependencies without it.

The declared compiler takes precedence over Mise. Cargo build scripts can
still request host helpers through `build_script_tools`. Struo caches each
toolchain archive separately and mounts the verified distribution read-only.
This requires x86_64 Linux, Bubblewrap and user namespaces. Actions that use
this compiler run locally, with one compiler selection per invocation. Use
`struo run` for binaries that depend on the private loader.

For a custom Nixpkgs output, omit `attrs.package` and put its reviewed
binary-cache `.narinfo` in `srcs`. Struo reads the `References`, `URL`, and
SHA-256 `NarHash` from it, and accepts archives compressed with xz or zstd as
well as uncompressed ones. `NarHash` covers the uncompressed archive, so a cache
can recompress a package without breaking the pin. The output must not reference
other store paths. Struo expands the archive into a private build directory. It
uses `https://cache.nixos.org` by default; set `attrs.binary_caches` to try other
mirrors. It never updates `/nix/store` or resolves a moving Nixpkgs revision.

Select the package only from targets that need it. A Starlark target kind
declares an `artifact` dependency, reads its `artifact_root`, and lists the
consumed paths as action inputs. Invoke a tool for the execution platform;
link a library built for the target architecture and ABI. The package does
not change the workspace's `PATH`. Products with Nix store references require
a compatible store layout and are not supported by this import.

Scripts can also request a [script environment](/reference/prelude/script_environment)
with `use` lines. Its `artifact_root` contains a `bin` directory with the requested
commands. The script's `PATH` points there. A `tool` binding instead exposes a
target's directory through a variable without adding commands to `PATH`.

For an executable, declare `dep("artifact_tools", ["artifact"])` and pass
the same environment and inputs to the action:

```starlark
env = {}
roots = _artifact_tool_inputs(ctx, {"GEN_ROOT": "tools/generator"}, env)
out = declare_output("generated.txt")
run_action(argv = [roots[0] + "/bin/generate"], env = env, inputs = roots, outputs = [out], stdout = out)
```

This binding requests tool isolation, as do the Cargo and Xcode
bindings below. Simply listing a library as an input does not. Struo stages
copies of the declared inputs and restricts host access to the command's
runtime, system libraries, shell and any explicit helper programs. The
action cannot search the host's `PATH`. Linux requires Bubblewrap with user
namespaces and macOS requires `sandbox-exec`. The same restrictions apply on
remote workers. Managed Struo workers supply their own launcher. Other images
must install the matching Struo binary at `/usr/local/bin/struo`. Give each
action a private working tree and allow the sandbox to run inside the worker.
If the launcher or sandbox is unavailable, Struo fails the action.

Struo resolves a bare entry command such as `sh` in `/bin`, `/usr/bin`, then
`/usr/local/bin`, never through the caller's `PATH`. For Tuist and Docker,
the selected worker image identifies the system shell and entry command.
Other placements use the orchestrator's executable digests. Explicit helper
digests always have to match on the executing machine. A mismatch fails the
action instead of caching a result from a different executable.

To try it with a Linux x86-64 library, save this as `struo.star` in an empty
directory:

```starlark
system_dependency(
    name = "musl",
    package = "musl-1.2.5-x86_64-linux",
)
```

```sh
struo --format json build musl
rm -r .struo/out
struo --format json build musl
test -f .struo/out/musl/root/lib/libc.a
```

With a fresh cache the first build misses and the second restores the deleted
library from Struo's cache. For a package that no public cache has, evaluate a
pinned Nixpkgs revision on a Nix-capable machine and build the exact output.
Export it with `nix copy --to 'file:///absolute/cache' <store-path>`, commit the
resulting `.narinfo`, and serve its `nar/` directory as a mirror. Use trusted
metadata from that worker or verify substitutes with Nix before committing
their metadata. Struo trusts the checked-in pin; it does not verify Nix
substituter signatures or fetch metadata from the mirror during an ordinary
build.

### Build a frozen derivation on a remote worker

When a package has no usable binary substitute, declare its exact derivation
and output instead of a `.narinfo`:

```starlark
system_dependency(
    name = "generator",
    srcs = ["generator-inputs.export"],
    derivation = "/nix/store/<derivation-hash>-generator.drv",
    store_output = "/nix/store/<output-hash>-generator",
    system = "x86_64-linux",
)
```

Prepare the export on a trusted Nix machine: evaluate the package at a pinned
Nixpkgs revision and realize its build inputs. Use `nix-store --export` to
bundle the `.drv`, the realized build inputs, and their transitive store paths.
Exclude the result being built. Struo hashes the export as an action input;
ordinary builds do not evaluate Nixpkgs or install Nix on the client.

Use a pinned Linux worker environment with Nix, Bash, bubblewrap, xz, and
support for nested user and network namespaces. Install the Struo Nix realizer
as a worker executable and put `nix-store`, `bwrap`, and `xz` on its system
`PATH`. Set the `environment` below to the same immutable
identifier as the execution provider's image, and `realizer` to its installed
path:

```starlark
use_infrastructure(
    execution = {
        "provider": "workers",
        "properties": {
            "nix": {
                "schema_version": 1,
                "environment": "<pinned worker environment>",
                "system": "x86_64-linux",
                "realizer": "/usr/local/bin/struo-nix-realize",
            },
        },
    },
)
```

Run `struo build --remote generator`, or select a target that depends on
it. `struo exec --remote` also passes the selected executor to tool producers.
On a miss, the worker builds one derivation in a temporary Nix store with
network and substitutes disabled, then returns the archive. Struo extracts it
as an `artifact_root` like an imported package. On a hit, Struo restores the
artifact without compiling it again. The worker rejects missing build inputs
and outputs with Nix store references. A build does not switch from binary
import to compilation automatically. Use `nix_closure` to schedule missing
prerequisites instead of supplying them all in the export.
Source mode requires an explicit remote selection; local event-trigger runs
can use binary imports.

### Schedule missing prerequisites with a frozen graph

Use `nix_closure` when Struo should build and cache the prerequisites as
separate graph actions. On a trusted preparation machine, use Nix 2.34 to
evaluate a pinned Nixpkgs revision and set `drv` to the exact root `.drv` path.
Run the Struo Nix freeze helper (installed here as `struo-nix-freeze`, with
Python 3.9 or later) with that path and a new output directory:

```sh
struo-nix-freeze "$drv" frozen
```

It writes `graph.json` and `seed.export` without building the scheduled
derivations. Pass `--prebuilt /nix/store/<hash>-name.drv` for each of the
prerequisites you have already realized, for example a compiler bootstrap or
a source fetcher that needs network access. The helper includes their outputs
and store references in the seed. Keep both generated files together and
review them as build inputs. The `nix-closure-frozen-graph` starter shows this
layout; replace its placeholder `graph.json` and `seed.export` with the
helper's output before building.

```starlark
nix_closure(
    name = "generator",
    srcs = ["frozen/graph.json"],
    seed_export = "frozen/seed.export",
    derivation = "/nix/store/<derivation-hash>-generator.drv",
    store_output = "/nix/store/<output-hash>-generator",
    system = "x86_64-linux",
)
```

Use the current worker realizer and set `schema_version = 2` in the worker
configuration above. Run `struo build --remote generator`. Delete the
generated output and repeat with the same shared cache to restore it without
realizing the derivations again. Consumers bind `generator` the same way as
`system_dependency`; the two kinds supply the same `artifact_root` contract.

Struo plans only derivations reachable from the selected root. Each worker
imports its direct prerequisites into a fresh store and builds one derivation.
Intermediate store exports retain the references needed by downstream Nix
builders. Only the final output must be relocatable outside `/nix/store`.
Scheduled derivations must run on the same Nix system and have known output
paths. The worker runs without network access or Nix substitutes, and the seed
must exclude outputs scheduled for compilation. Updating the shared seed
invalidates actions that consume it. Struo does not run Nix on the client.

### Bind tools to native consumers

Keep Cargo dependencies in `Cargo.toml` and `Cargo.lock`. On the
`cargo_workspace` target in `struo.star`, bind a package to the crate whose
`build.rs` needs it:

```starlark
bind = {
    "proto_codegen": {"PROTOC_ROOT": "tools/protoc"},
    "openssl-sys": {"OPENSSL_DIR": "openssl"},
},
```

`proto_codegen` is a Cargo workspace package. `openssl-sys` comes from the
registry: any package in the resolved graph can be bound. A name that isn't in
the resolved graph fails with the closest package names, even when you build
only one target. Its build script can
read `PROTOC_ROOT` and invoke `bin/protoc` below it. Other crates, even those
with their own build scripts, receive neither the dependency nor the variable.
This does not add linker flags or link libraries to the Rust product.

The bound build script keeps its compiler drivers, Cargo metadata helpers and
resolved `build_script_tools`. Set `build_script_tools = []` to omit optional
host tools. Struo exposes individual files, not complete host installations.
Tools that need additional programs, headers, SDKs or runtime data must bring
those inputs with them. A compiler version probe does not imply that its
entire host SDK is available.

On an `xcode_workspace` target, name the native target and its shell phase:

```starlark
bind = {
    "App": {"Generate API": {"PROTOC_ROOT": "tools/protoc"}},
    "*": {"SwiftLint": {"SWIFTLINT_ROOT": "tools/swiftlint"}},
},
```

That phase can invoke `"$PROTOC_ROOT/bin/protoc"`. The `*` entry binds the
`SwiftLint` phase in every target that has one, including targets added later. The other phases do not
receive the variable or add the tree to their action inputs. Phase cacheability
still follows the Xcode input and output declarations. Xcode, the SDK, and
signing identities still come from a compatible executor.

Use workspace-relative target IDs for both bindings. Tool roots are declared
action inputs and do not modify `PATH`. Event triggers use the dependency
closure of each selected target, so no extra declaration is needed in a
trigger. For scripts, use the [`tool` header](/guide/scripted/dependencies#declare-a-program).

## Loops

Every `struo.star`, and every file it loads, can call these helpers to write a
[`loop`](/reference/prelude/loop) target. Inside the function that
`loop(run = ...)` names, a step runs and returns its result. In a `steps` list,
it returns a plain value the loop's attributes hold, so a typo in a helper's
arguments fails when the file loads, and a wrong step reference fails when the
loop is analyzed. A file may define its own function with one of these names; its
definition wins in that file.

### Results

What a step returns inside a loop function has three fields:

- `.ok`: a verb step passed, a review has no findings of severity `error` or
  `warning`, a person said yes or approved, or an `edit` changed the code to
  something the run did not have yet.
- `.output`: the data of an `ask_agent`, the findings of a `review`, or the
  targets and failures of a verb step.
- `.note`: what a person wrote with an answer to `ask_person`.

`build`, `test`, `lint`, `verb`, and `review` start at once, and the function
goes on; reading a field waits for them, so checks in a row run together. Every
other step waits for the checks before it. A step that cannot run, for example
because a credential is missing, stops the run for a person to look at and never
reaches the function.

`feedback` takes a result or a list of results and hands the step the reasons of
those that are not ok. `sees` takes a list of results and hands the step what they
returned. `advisory = True` lets the function act without reading a check's
result.

### Steps

- `edit(name, agent = None, command = None, candidates = 1, when = None, sees = [], feedback = None)`:
  an agent, or a fixed command such as `["cargo", "update"]`, changes the code,
  and Struo commits the result. Set exactly one of `agent` and `command`.
  `candidates` starts that many attempts in parallel.
- `review(name, agent, target = None, reuse = "run", when = None, sees = [], advisory = False)`:
  an agent returns findings about the latest commit, for `target` or the whole
  workspace. `reuse = "across_runs"` lets a later run reuse the result.
- `ask_agent(name, agent, output, reuse = "run", when = None, sees = [], feedback = None)`:
  an agent returns data matching the package-relative JSON Schema `output`. It
  cannot change code.
- `ask_person(name, question, output = None, when = None, sees = [])`: asks a
  person and waits for the answer. In a function the answer is yes or no with an
  optional note, and each call is a new question. In a `steps` list the answer is
  any JSON, structured when `output` names a schema.
- `build(targets = [], affected = False, rerun = False, name = "build", when = None, advisory = False)`,
  `test(...)`, and `lint(...)` take the same arguments, with `name` defaulting
  to `test` and `lint`. They apply the verb to the targets at the latest
  commit. `affected = True` selects the targets the change can reach, and
  `rerun = True` ignores earlier results. A target is a workspace path such as
  `"services/payments"`; in a `steps` list, `input("name")` takes it from the
  loop's inputs.
- `verb(verb, targets = [], name = None, affected = False, rerun = False, when = None, advisory = False)`
  applies any other verb; `name` defaults to the verb.
- `action(name, effect, without_approval = False, when = None, sees = [])`:
  changes something outside the repository. Forge modules such as
  `open_pull_request` build actions.

These work only inside a loop function:

- `changed(*globs)`: whether the change since the run's base touches matching
  paths.
- `permission(name, by, agents)`: waits until a person with the role `by` lets
  the run use `agents`. Each call asks once. On a server, only a person on the
  server can grant; on this machine, `struo loop grant` does at an interactive
  terminal.
- `wait_for(name, observe, approval = False)`: waits until the command `observe`
  reports that a state holds, which is ok, or fails, which is not. It prints
  `{"state": "holds"}`, `"fails"`, or `"pending"`, with the commit it describes as
  `"revision"`; the other fields it prints reach the step that gets the result as
  `feedback`. `approval = True` counts it as an approval, which an action that
  merges needs.

A name that ends in `:` and a number is refused, because Struo names a step's
later calls that way, such as `confirm:2`.

### Conditions in a `steps` list

- `require(*conditions, else_back_to = None, name = None)`: the run continues
  when every condition holds. When one fails, the run goes back to the earlier
  `edit` or `ask_agent` that `else_back_to` names, or fails without it. An
  unnamed `require` is named `require`, then `require_2`, and so on.

`when` takes a condition, a list of conditions that must all hold, or
`any_of(...)`; the step runs only when it holds. `sees` names earlier steps
whose outputs reach the step as data. Inside a function, these helpers fail and
name what to write instead.


- `passed(step)` and `failed(step)`: a verb step succeeded, or failed, at the
  latest commit.
- `clear(step, blocking = ["error", "warning"])`: a `review`, `ask_agent`, or
  `ask_person` step has no findings at those severities.
- `touches(*globs)`: the change since the run's base touches matching paths.
- `answered(step)`: a person answered the `ask_person` step.
- `any_of(*conditions)`: at least one condition holds.
- `observed(name, observe, approval = False)`: a command reports the state, as
  forge modules do. `observe` prints `{"state": "holds"}`, `"fails"`, or
  `"pending"`, with the commit it describes as `"revision"`. `approval = True`
  counts it as an approval, which an action that merges needs.
- `granted(name, by, for_run = False)`: a person with the role `by` allowed
  what the steps after this `require` can do, up to the next `require`. Use it
  only directly in a `require`; each grant needs its own `name`. A grant covers
  the commit those steps start from and the commits they make, so a send-back
  into them asks again, unless `for_run = True` keeps one grant for the whole
  run. On a server, only a person on the server can grant; on this machine,
  `struo loop grant` does at an interactive terminal.

### Effects and commands

- `effect(observe, apply, merges = False, push = False, protected_paths = [])`:
  `observe` prints `{"done": true}` when the destination is already in the
  intended state, and `apply` brings it there. `push = True` pushes the run's
  branch before `observe`. An effect with `merges = True` always needs an
  observed approval. `protected_paths` lists globs the destination treats as
  configuration, such as CI workflows; a loop holding the effect fails any
  agent's commit that touches them.
- `command(argv, secrets = {}, timeout_seconds = 120, literals = {})`: a command that runs on
  the machine running the loop, outside any sandbox. `secrets` maps an
  environment variable to a `secret(...)`. Arguments may use `{revision}`,
  `{branch}`, `{base}`, `{run_id}`, `{call_id}` (an id that stays the same when a
  run repeats a call), `{summary}` (a Markdown file), `{input:<dot path>}`,
  `{output:<step>}` (a JSON file), and `{literal:<name>}`, the text `literals`
  holds under that name. Pass text an agent or a person wrote through `literals`,
  so nothing inside it is replaced.

### Agents

- `agent(harness, program, args, prompt, env = {}, model = None, pins_model = True, upstreams = [], allow = [], read_only = [], home_files = [], timeout_seconds = 3600, memory_mb = 2048)`
  describes an agent CLI for a harness module. `args` and `env` may use
  `{prompt}` (the prompt text), `{request}` (a JSON file with the task data),
  `{output}` (the file the agent writes its JSON result to), `{output_schema}`,
  `{model}`, and `{upstream:<name>}` (the proxy URL for an upstream).
  `read_only` lists host paths the agent sees, and may use `{which:<program>}`
  for the program's path on `PATH` and `{which_root:<program>}` for its install
  prefix, two directories up. `home_files` lists files under the user's home
  that the sandbox's private home gets a copy of.
- `upstream(name, url, header, value, secret, methods, path_prefixes)`: a
  service the step proxy forwards to, adding `header` with `value`, in which
  `{secret}` stands for the secret's value. The agent never sees the value.
- `amp(prompt, model = None, timeout_seconds = 3600)` runs the Amp CLI in
  execute mode against `https://ampcode.com` through the proxy. Its `amp`
  secret comes from the user configuration, then `AMP_API_KEY`. Amp picks its
  own model, so `model` is only recorded.
- `claude(prompt, model = None, timeout_seconds = 3600)` runs Claude Code in
  print mode against `https://api.anthropic.com` through the proxy, passing
  `--model` when `model` is set. Its `anthropic` secret comes from the user
  configuration, then `ANTHROPIC_API_KEY`.

`prompt` is a package-relative Markdown file.

### GitHub

These helpers run the `gh` CLI with the `forge-write` secret as `GH_TOKEN`,
taken from the user configuration, then `GH_TOKEN`, then `gh auth token`.

- `open_pull_request(title, name = "open_pull_request", when = None, sees = [])`
  pushes the run's branch and opens a pull request into the base branch with
  the run's summary as its body, unless one is already open. In a `steps`
  list, `title` may use the command placeholders, such as
  `"Fix #{input:issue.number}"`.
- `comment_on_issue(body, issue = None, name = "comment_on_issue", when = None)`
  comments on an issue, by default the one whose number is the input
  `issue.number`. Continuing a run never posts the same comment twice.
- `wait_for_approval(name = "approval")`, inside a function, waits until a
  person approves the pull request's current head commit, which is ok, or
  requests changes on it, which is not. As `feedback` it hands over the text of
  those reviews, but not comments on single lines.
- `merge(name = "merge", when = None)` squash-merges the pull request only when
  its head is still the verified commit.
- `approved()`, in a `steps` list, holds when the pull request's review decision is approved and
  a reviewer approved its current head commit, fails when a reviewer's latest
  review requests changes on that commit, and is pending otherwise, including
  when the only approval is of an earlier commit. It counts as an approval.
- `no_requested_changes()`, in a `steps` list, fails when a reviewer's latest review requests
  changes on the current head commit and holds otherwise.
- Opening and merging a pull request protect `.github/**`, so a commit made for an agent can never
  change the workflows that run when the branch is pushed.

### Secrets

`secret`, `secret_from_env`, `secret_from_command`, `secret_from_file`,
`secret_from_user_config`, and `secret_from_provider` take the same arguments
as in [Secrets](#secrets), and declare the secrets that `command(secrets = ...)`
and `upstream(secret = ...)` use.
