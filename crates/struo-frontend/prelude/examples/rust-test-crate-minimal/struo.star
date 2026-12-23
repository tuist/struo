def greeting():
    rust_library(
        name = "greeting",
        srcs = ["src/**/*.rs"],
        deps = ["../words/words"],
        crate_name = "greeting",
        edition = "2021",
    )

    rust_test(
        name = "greeting_test",
        crate = "./greeting",
        labels = ["unit"],
    )

directory("greeting", greeting)

def words_targets():
    rust_library(
        name = "words",
        srcs = ["src/**/*.rs"],
        visibility = ["public"],
        crate_name = "words",
        edition = "2021",
    )

directory("words", words_targets)
