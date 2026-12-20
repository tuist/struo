def _resolve(ctx):
    return {
        "targets": [{
            "name": "summary",
            "kind": "journal_summary",
            "attrs": {"message": host_file_read(workspace_root() + "/project.txt").strip()},
        }],
        "roots": [],
    }

def _build(ctx):
    out = declare_output("summary.txt")
    write_path(out, ctx["attr"]["message"])
    return {"out": out}

journal_seed = target_kind(resolver = _resolve)
journal_summary = target_kind(
    attrs = [attr("message", "string", required = True)],
    verbs = [verb("build", ["default"])],
    impl = _build,
)
