def _copy(ctx):
    out = ctx.actions.declare_file(ctx.label.name + ".txt")
    ctx.actions.run(
        executable = "/bin/sh",
        arguments = ["-c", 'if [ -n "$1" ]; then printf x >> "$1"; fi; /bin/cat "$2" >> "$3"', "copy", ctx.attr.counter, ctx.file.src.path, out.path],
        inputs = [ctx.file.src],
        outputs = [out],
    )
    if not ctx.attr.alias:
        return [DefaultInfo(files = depset([out]))]
    alias = ctx.actions.declare_file("alias.txt")
    ctx.actions.symlink(output = alias, target_file = out)
    unused = ctx.actions.declare_file("unused")
    ctx.actions.run(executable = "/usr/bin/false", outputs = [unused])
    return [DefaultInfo(files = depset([alias])), OutputGroupInfo(unused = depset([unused]))]

compat_copy = rule(
    implementation = _copy,
    attrs = {"src": attr.label(allow_single_file = True), "counter": attr.string(), "alias": attr.bool()},
)

def _executable(ctx):
    tool = ctx.actions.declare_file("tool.sh")
    if ctx.attr.use_symlink:
        generated = ctx.actions.declare_file("generated.sh")
        ctx.actions.write(generated, "#!/bin/sh\necho ran\n")
        ctx.actions.symlink(output = tool, target_file = generated, is_executable = True)
    else:
        ctx.actions.write(tool, "#!/bin/sh\necho written\n", is_executable = True)
    out = ctx.actions.declare_file(ctx.label.name + ".txt")
    ctx.actions.run(
        executable = "/bin/sh",
        arguments = ["-c", '"$1" > "$2"', "exec", tool.path, out.path],
        inputs = [tool],
        outputs = [out],
    )
    return [DefaultInfo(files = depset([out]))]

compat_executable = rule(implementation = _executable, attrs = {"use_symlink": attr.bool()})

def _test(ctx):
    if ctx.attr.poison:
        fail("MANUAL TARGET MUST NOT BE ANALYZED")
    executable = ctx.actions.declare_file(ctx.label.name + ".sh")
    ctx.actions.write(executable, ctx.attr.script, is_executable = True)
    symlinks = {}
    if ctx.file.payload:
        symlinks["data/renamed.txt"] = ctx.file.payload
        if ctx.file.empty:
            symlinks["empty"] = ctx.file.empty
        if ctx.attr.generated:
            generated = ctx.actions.declare_file("generated.txt")
            ctx.actions.write(generated, "generated")
            symlinks["data/gen.txt"] = generated
    return [
        DefaultInfo(executable = executable, runfiles = ctx.runfiles(symlinks = symlinks)),
        RunEnvironmentInfo(environment = ctx.attr.runtime_env),
    ]

compat_test = rule(
    implementation = _test,
    test = True,
    attrs = {
        "script": attr.string(default = "#!/bin/sh\nexit 0\n"),
        "payload": attr.label(allow_single_file = True),
        "empty": attr.label(allow_single_file = True),
        "generated": attr.bool(),
        "runtime_env": attr.string_dict(),
        "poison": attr.bool(),
    },
)
