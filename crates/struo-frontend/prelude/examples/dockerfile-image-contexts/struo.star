oci_pull(
    name = "alpine",
    digest = "sha256:25109184c71bdad752c8312a8623239686a9a2071e8825f20acb8f2198c3f659",
    image = "docker.io/library/alpine",
)

go_binary(
    name = "hello",
    srcs = ["main.go"],
    cgo = False,
    goos = "linux",
    strip = True,
)

dockerfile_image(
    name = "hello_image",
    dependencies = {"images": ["alpine"], "programs": ["hello"]},
    context = "docker",
    context_names = {"alpine": "alpine:3.23"},
    dockerfile = "docker/Dockerfile",
    pull = False,
    tag = "struo-dockerfile-contexts:latest",
)

workspace(
    projects = [".", "docker"],
)
