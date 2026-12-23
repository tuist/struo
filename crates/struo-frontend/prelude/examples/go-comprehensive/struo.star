go_dependencies(
    name = "GoDependencies",
    srcs = ["go.mod", "go.sum", "vendor/modules.txt"],
    resolver_inputs = ["go.mod", "go.sum", "vendor/modules.txt"],
)

go_source(
    name = "GreetingSources",
    srcs = ["internal/greeting/punctuation.go"],
    importpath = "example.com/struo-go-comprehensive/internal/greeting",
    package = "./internal/greeting",
)

go_library(
    name = "Greeting",
    srcs = ["internal/greeting/greeting.go"],
    deps = ["GoDependencies"],
    dependencies = {"embed": ["GreetingSources"]},
    importpath = "example.com/struo-go-comprehensive/internal/greeting",
    package = "./internal/greeting",
)

go_binary(
    name = "Hello",
    srcs = ["cmd/hello/main.go"],
    deps = ["Greeting", "GoDependencies"],
    package = "./cmd/hello",
)

go_binary(
    name = "HelloLinux",
    srcs = ["cmd/hello/main.go"],
    deps = ["Greeting", "GoDependencies"],
    goarch = "amd64",
    goos = "linux",
    package = "./cmd/hello",
    strip = True,
)

go_test(
    name = "GreetingTests",
    srcs = ["internal/greeting/greeting_test.go"],
    deps = ["GoDependencies"],
    dependencies = {"target_under_test": ["Greeting"]},
    cover_packages = ["example.com/struo-go-comprehensive/internal/greeting"],
    coverage = True,
    labels = ["unit"],
    package = "./internal/greeting",
)
