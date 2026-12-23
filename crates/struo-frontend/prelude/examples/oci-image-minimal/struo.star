go_binary(
    name = "hello",
    srcs = ["main.go"],
    cgo = False,
    goos = "linux",
    strip = True,
)

oci_layer(
    name = "hello_layer",
    dependencies = {"programs": ["hello"]},
)

oci_image(
    name = "hello_image",
    dependencies = {"layers": ["hello_layer"]},
    tag = "struo-hello:latest",
)
