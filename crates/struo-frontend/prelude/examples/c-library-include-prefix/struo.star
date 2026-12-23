def app():
    c_library(
        name = "doubled",
        srcs = ["doubled.c"],
        deps = ["../native/answer/answer"],
        hdrs = ["doubled.h"],
    )

directory("app", app)

def native_answer():
    c_library(
        name = "answer",
        srcs = ["src/answer.c", "src/answer_internal.h"],
        visibility = ["public"],
        hdrs = ["public/answer.h"],
        include_prefix = "answer",
        strip_include_prefix = "public",
    )

directory("native/answer", native_answer)
