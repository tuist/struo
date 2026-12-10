RustCrate = provider(fields = ["output", "closure"])

def _compile(ctx):
    name = ctx.label.name
    output = ctx.actions.declare_file(name + ("/app" if ctx.attr.binary else "/lib" + name + ".rlib"))
    deps = [dep[RustCrate] for dep in ctx.attr.deps]
    inputs = depset(transitive = [dep.closure for dep in deps])
    args = ctx.actions.args()
    args.add_all(["--edition=2021", "--crate-name", name, "--crate-type", "bin" if ctx.attr.binary else "rlib", "-C", "codegen-units=16", "-o", output.path])
    for dep in deps:
        args.add_all(["--extern", dep.output.basename[3:-5] + "=" + dep.output.path])
    for dep in inputs.to_list():
        args.add_all(["-L", "dependency=" + dep.dirname])
    args.add(ctx.file.src)
    ctx.actions.run(
        executable = ctx.attr.rustc,
        arguments = [args],
        inputs = depset([ctx.file.src], transitive = [inputs]),
        outputs = [output],
        use_default_shell_env = True,
        mnemonic = "Rustc",
    )
    return [DefaultInfo(files = depset([output])), RustCrate(output = output, closure = depset([output], transitive = [inputs]))]

rust_crate = rule(implementation = _compile, attrs = {
    "binary": attr.bool(),
    "deps": attr.label_list(providers = [RustCrate]),
    "rustc": attr.string(mandatory = True),
    "src": attr.label(allow_single_file = [".rs"], mandatory = True),
})
