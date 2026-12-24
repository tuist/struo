github_release(name = "crane", repository = "google/go-containerregistry")

oci_pull(
    name = "alpine",
    digest = "sha256:25109184c71bdad752c8312a8623239686a9a2071e8825f20acb8f2198c3f659",
    image = "docker.io/library/alpine",
    tools = ["./crane"],
)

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
    dependencies = {"base": ["alpine"], "layers": ["hello_layer"]},
    tag = "struo-hello:latest",
)

oci_load(
    name = "hello_load",
    dependencies = {"image": ["hello_image"]},
)

oci_push(
    name = "hello_push",
    dependencies = {"image": ["hello_image"]},
    remote_tags = ["latest"],
    repository = "registry.example.com/team/hello",
    tools = ["./crane"],
)

oci_index(
    name = "hello_index",
    dependencies = {"images": ["hello_image"]},
)
