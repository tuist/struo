# Local execution state

Some compilers keep their own files between runs to do less work. Local execution
state gives an action a private directory for them, so that an edit compiles faster. When a command can't build without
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

## Share results before using state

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

## Fill the state before the first edit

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

## Where state works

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
