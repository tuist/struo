RustCrate = provider(fields = ["name", "output", "closure"])

def _compile(ctx):
    name = ctx.label.name
    output = ctx.actions.declare_output("app" if ctx.attrs.binary else "lib" + name + ".rlib")
    deps = [dep[RustCrate] for dep in ctx.attrs.deps]
    inputs = {artifact: None for dep in deps for artifact in dep.closure}
    args = cmd_args(ctx.attrs.rustc, "--edition=2021", "--crate-name", name, "--crate-type", "bin" if ctx.attrs.binary else "rlib", "-C", "codegen-units=16", "-o", output.as_output())
    for dep in deps:
        args.add("--extern", cmd_args(dep.name, dep.output, delimiter = "="))
    for dep in inputs:
        args.add("-L", cmd_args(dep, parent = 1, format = "dependency={}"))
    args.add(ctx.attrs.src)
    ctx.actions.run(args, env = {"PATH": ctx.attrs.path}, category = "rustc", identifier = name)
    return [DefaultInfo(default_output = output), RustCrate(name = name, output = output, closure = [output] + list(inputs))]

rust_crate = rule(impl = _compile, attrs = {
    "binary": attrs.bool(default = False),
    "deps": attrs.list(attrs.dep(providers = [RustCrate])),
    "path": attrs.string(),
    "rustc": attrs.string(),
    "src": attrs.source(),
})

def _platforms(ctx):
    return [DefaultInfo(), ExecutionPlatformRegistrationInfo(platforms = [ExecutionPlatformInfo(
        label = ctx.label.raw_target(),
        configuration = ConfigurationInfo(constraints = {}, values = {}),
        executor_config = CommandExecutorConfig(local_enabled = True, remote_enabled = False, remote_cache_enabled = False),
    )])]

platforms = rule(impl = _platforms, attrs = {})
