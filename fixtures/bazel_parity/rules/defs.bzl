def _stamp_impl(ctx):
    out = ctx.actions.declare_file(ctx.label.name + ".txt")
    ctx.actions.write(out, ctx.attr.text + "\n")
    return [DefaultInfo(files = depset([out]))]

stamp = rule(
    doc = "Writes `text` to <name>.txt.",
    implementation = _stamp_impl,
    attrs = {"text": attr.string(mandatory = True)},
)
