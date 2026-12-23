go_module_resolution(
    name = "resolve",
    srcs = ["go.mod"],
)

go_module_metadata(
    name = "metadata",
    srcs = ["go.mod"],
    local = ".",
    module_path = "example.com/struo-go-resolution",
)

go_package_probe(
    name = "packages",
    srcs = ["go.mod", "hello.go"],
    pattern = "./...",
    state = "{\"package\":\"\",\"module\":\"example.com/struo-go-resolution\",\"work\":\"\",\"vendor\":\"\",\"vendor_manifest\":\"\",\"sum_files\":[],\"metadata\":{},\"selected\":{\"example.com/struo-go-resolution\":\"\"},\"sources\":{\"example.com/struo-go-resolution\":{\"path\":\"example.com/struo-go-resolution\",\"version\":\"\",\"local\":\".\"}},\"cgo\":false,\"tags\":[],\"inventory\":[\"go.mod\",\"hello.go\"]}",
    tests = False,
)

go_package_dependencies(
    name = "dependencies",
    srcs = ["go.mod"],
    local_sources = [],
    state = "{\"package\":\"\",\"work\":\"\",\"vendor\":\"\",\"vendor_manifest\":\"\",\"sum_files\":[],\"metadata\":{},\"graph_files\":[\"go.mod\"],\"inventory\":[\"go.mod\",\"hello.go\"]}",
)
