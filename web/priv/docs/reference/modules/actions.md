# Actions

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

## Outputs and paths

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

## Run a command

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
| `inherit_parent_env` | `False` | Also pass your shell's environment. Explicit `env` values win. Needs `sandbox = "off"` and network access |
| `secrets`, `secret_caching` | `None` | See [Secrets in actions](/reference/modules/secrets#secrets-in-actions) |
| `stdout`, `stderr` | `None` | Files that receive the stream. List them in `outputs` too, or a cached result doesn't bring them back |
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
| `local_state` | `None` | See [Local execution state](/reference/modules/local-state) |
| `local_args` | `[]` | Arguments that make the command use `local_state`. See [Share results before using state](/reference/modules/local-state#share-results-before-using-state) |
| `rewritten_inputs` | `[]` | Entries of `inputs` that the command itself changes. See [Actions](#actions) |
| `track_reads`, `untracked_entries` | `False`, `[]` | See [Read-only commands](#read-only-commands) |
| `private_artifact_outputs` | `False` | See [Deferred planning](/reference/modules/deferred#declare-actions-during-a-build) |
| `requires_toolchain`, `relocatable`, `normalize_roots` | `None`, `False`, `[]` | See [Toolchains](/reference/modules/toolchains) |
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

## Reserve memory and CPU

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

## Sandboxes and network access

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

## Read-only commands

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

## Share a machine between commands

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

## Let the compiler report its inputs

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

## Release an output early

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
must set [`accepts_ready_dependencies`](/reference/modules/schema#start-before-dependencies-finish). If the
command later fails, or the file changed, the build fails.

## Build long command lines

`cmd_args(args, use_arg_file = None, *, format = None, before_each = None)` builds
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

## Name and describe actions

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

`source_files` takes a plain list when you know the paths.
`_action_source_files(paths)` makes one from workspace paths. It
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
