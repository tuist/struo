def _stamp_impl(ctx):
    out = declare_output(ctx["label"]["name"] + ".txt")
    write_path(out, ctx["attr"]["text"] + "\n")
    return {"label_id": ctx["label"]["id"], "default_output": out}

stamp = target_kind(
    docs = "Writes `text` to <name>.txt.",
    attrs = [attr("text", "string", required = True, docs = "Text to write.")],
    providers = ["default_output"],
    capabilities = [capability("build", ["default"])],
    impl = _stamp_impl,
)
