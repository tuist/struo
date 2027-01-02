load("rules/build.star", "compile_objects")

objects = compile_objects(glob(["src/*.c"]))
filegroup(name = "objects", srcs = objects)
alias(name = "inputs", actual = "./objects")
genrule(name = "link", srcs = ["./inputs"], cmd = "gcc $(SRCS) -o $@", outs = ["example"])
genrule(name = "release", srcs = ["./link"], cmd = "strip -o $@ $<", outs = ["linenoise_example"])
