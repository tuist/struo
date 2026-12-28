script(
    name = "bundle",
    path = "scripts/bundle.sh",
)

genrule(
    name = "summary",
    srcs = ["./bundle"],
    cmd = "wc -l < $< > $@",
    outs = ["lines.txt"],
)
