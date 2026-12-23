artifact(
    name = "site",
    srcs = ["public/**/*"],
    interfaces = {
        "dev.struo.static-http.v1": {"payload": "content", "spec": {"index": "index.html", "root": "public"}},
    },
)
