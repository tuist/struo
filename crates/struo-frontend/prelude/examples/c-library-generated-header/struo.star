genrule(
    name = "config_header",
    srcs = ["config.h.in"],
    cmd = "sed 's/@ANSWER@/42/' $< > $@",
    outs = ["config.h"],
)

c_library(
    name = "answer",
    srcs = ["src/*.c", "./config_header"],
)
