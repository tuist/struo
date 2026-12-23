def targets():
    genrule(
        name = "version_c",
        srcs = ["version.c.in"],
        outs = ["version.c"],
        cmd = "sed s/@VERSION@/7/ $< > $@",
    )

    # `internal.h` in `srcs` is private. Dependents include the public header as
    # `codes/codes.h`.
    c_library(
        name = "codes",
        srcs = [
            "codes.c",
            "internal.h",
            "./version_c",
        ],
        hdrs = ["public/codes.h"],
        include_prefix = "codes",
        strip_include_prefix = "public",
    )

    # Includes `codes/codes.h` and `native/answer/answer.h`, the second by its
    # workspace path.
    c_library(
        name = "combined",
        srcs = ["combined.c"],
        deps = [
            "./codes",
            "native/answer/answer",
        ],
    )
