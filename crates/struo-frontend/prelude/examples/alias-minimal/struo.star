genrule(
    name = "version_file",
    srcs = ["VERSION"],
    cmd = "cp $< $@",
    outs = ["version.txt"],
)

alias(
    name = "version",
    actual = "./version_file",
)
