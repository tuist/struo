genrule(
    name = "shout",
    srcs = ["greeting.txt"],
    cmd = "tr a-z A-Z < $< > $@",
    outs = ["greeting.upper.txt"],
)
