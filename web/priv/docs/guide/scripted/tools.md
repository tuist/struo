# Use a Pinned Tool in a Script

Give a script a tool that Struo downloads or builds, so everyone runs the same
version without installing it.

## Use a tool from the graph

This example uses `protoc`, the compiler for Protocol Buffers. Declare it in
`struo.star`, and run `struo lock` to pin its version:

```starlark
github_release(name = "protoc", repository = "protocolbuffers/protobuf")
```

[System Dependencies](/guide/graph/system-dependencies) explains the pin and shows
how to declare a library. Name the target in a `tool` line:

```sh
#!/usr/bin/env -S struo exec -- sh
# struo tool "protoc"
# struo input "schema.proto"
# struo output "schema.pb"

"$PROTOC_ROOT/bin/protoc" --descriptor_set_out=schema.pb schema.proto
```

Before the script starts, Struo gets the tool ready and sets `$PROTOC_ROOT` to
its directory. A new version of the tool runs the script again.

The target must provide a directory of files, as `github_release`, `http_release` and
`system_dependency` do. A `genrule` doesn't, and Struo says that the tool `must provide an artifact root`.
To use a file that a `genrule` writes, turn the script into a target that
[depends on it](/guide/graph/#connect-targets-with-dependencies).

## Know the variable's name

Struo takes the last part of the target's name, writes it in capitals, replaces
dots and hyphens with underscores, and adds `_ROOT`. `tools/my-generator`
becomes `$MY_GENERATOR_ROOT`.

If two tools end up with the same name, choose one yourself:

```sh
# struo tool "OTHER_ROOT=other/my-generator"
```

## Write the script for a closed environment

A script with a `tool` line sees only its declared inputs and tools. This changes
how you write it:

- Use `sh` or `bash` as the interpreter. For Python or Node.js, write a short
  shell script that starts the interpreter from a tool's directory.
- Call programs through a tool's variable. Programs installed on your computer
  aren't available, but the shell's own commands are.
- On Linux, install [Bubblewrap](https://github.com/containers/bubblewrap).
  Without it, the script fails instead of running with full access.

These rules also apply when the script [runs remotely](/guide/infrastructure/remote-execution).

## Next steps

- [System Dependencies](/guide/graph/system-dependencies): declare the tool.
- [Inputs and Outputs](/guide/scripted/caching): the other lines a script can
  have.
