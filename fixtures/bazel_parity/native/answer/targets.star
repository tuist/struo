def targets():
    c_library(
        name = "answer",
        srcs = ["answer.c"],
        hdrs = ["answer.h"],
        includes = ["."],
    )
