github_release_metadata(
    name = "release",
    refresh = "1",
    url = "https://api.github.com/repos/jqlang/jq/releases/tags/jq-1.8.2",
)

github_release_asset(
    name = "jq",
    refresh = "1",
    sha256 = "b1c22172dd303f3be49e935aa56aa48a8b7a46e0bc838b4997d3bb451495870f",
    url = "https://github.com/jqlang/jq/releases/download/jq-1.8.2/jq-linux-amd64",
)
