genrule(
    name = "stamp",
    cmd = "echo generated > $@",
    outs = ["stamp.txt"],
)

filegroup(
    name = "data",
    srcs = ["data/*.txt", "./stamp"],
)
