# `zig_generated_library`

A `zig_generated_library` runs one of your programs to write a Zig file, and provides that file
as a module. Declare one when Zig code comes from a schema or another input.

## Example

```starlark
zig_generated_library(
    name = "types",
    srcs = ["schema.json"],
    deps = ["parser"],
    dependencies = {"generator": ["codegen"]},
    args = ["--schema", "schema.json", "--output", "{output}"],
    import_name = "types",
)
```

`codegen` is a target that builds a program, such as a
[`zig_binary`](/reference/prelude/zig_binary). Struo replaces `{output}` with the path of the
file to write.

Print the complete starter, with its source files:

```sh
struo query example zig_generated_library zig-generated-library
```

## Attributes

| Attribute | Type | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `import_name` | string | no | target name | Name other modules use with `@import` |
| `import_names` | map&lt;string, string&gt; | no | `{}` | Rename dependency imports by dependency name or import name |
| `extra_srcs` | list&lt;string&gt; | no | `[]` | More files that are inputs of targets that compile the module |
| `data` | list&lt;string&gt; | no | `[]` | Run-time files passed on to dependents |
| `zigopts` | list&lt;string&gt; | no | `[]` | More flags for this module |
| `output_name` | string | no | `generated.zig` | Name of the generated file |
| `args` | list&lt;string&gt; | yes |  | Arguments of the generator. At least one must contain `{output}` |
| `env` | map&lt;string, string&gt; | no | `{}` | Environment variables of the generator |

## Dependency Edges

| Edge | Accepts | Description |
| --- | --- | --- |
| `deps` | `zig_module`, `zig_dependency_set`, `c_provider`, `llvm_ir_provider` | Modules that the generated code imports |
| `generator` | `struo_executable` | Exactly one program, built for this computer |

## Providers and verbs

The target emits `zig_module`.

| Verb | Output groups |
| --- | --- |
| `build` | `default` |

## How the generator runs

Struo starts the program from the workspace root, without a shell. List every file it reads in
`srcs`. Those files, the program, and its run-time files are inputs, so changing one runs it
again. The program must write the same bytes for the same inputs.

`srcs` are inputs of the generator only. They do not become part of the module.
