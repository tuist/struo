http_release(
    name = "terraform",
    checksums = "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_SHA256SUMS",
    urls = {
        "linux-arm64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_linux_arm64.zip",
        "linux-x86_64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_linux_amd64.zip",
        "macos-arm64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_darwin_arm64.zip",
        "macos-x86_64": "https://releases.hashicorp.com/terraform/{version}/terraform_{version}_darwin_amd64.zip",
    },
    version = "1.17.3",
)
