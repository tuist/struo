def targets():
    filegroup(
        name = "extras",
        srcs = ["opt.txt"],
    )

    genrule(
        name = "parts",
        srcs = ["base.txt"] + select({
            "opt": ["./extras"],
            "default": [],
        }) + select({
            "lto_on": ["lto.txt"],
            "default": [],
        }),
        outs = ["parts.txt"],
        cmd = "cat $(SRCS) | tr '\\n' ' ' > $@",
    )

    alias(
        name = "latest",
        actual = "./parts",
    )
