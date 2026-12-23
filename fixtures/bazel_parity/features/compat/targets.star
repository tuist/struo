def targets():
    # The `musl` token and the `linux_musl` platform are declared in the root
    # struo.star.
    genrule(
        name = "linux_only",
        outs = ["linux.txt"],
        cmd = "echo linux > $@",
        target_compatible_with = select({
            "linux": [],
            "default": ["incompatible"],
        }),
    )

    genrule(
        name = "musl_only",
        outs = ["musl.txt"],
        cmd = "echo musl > $@",
        target_compatible_with = ["musl"],
    )

    # Incompatible through its source, without a constraint of its own.
    genrule(
        name = "uses_musl",
        srcs = ["./musl_only"],
        outs = ["uses.txt"],
        cmd = "cat $< > $@",
    )
