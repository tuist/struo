mix_hex_source(
    name = "hex-source",
    checksum = "a0cb522801dffb1c49fe6e30561badffc7b6d0e180db1300df759faa22062855",
    outer_checksum = "928f6495066506077862c0d1646609eed891a4326bee3126ba54b60af61febb1",
    package = "telemetry",
    urls = ["https://repo.hex.pm/tarballs/telemetry-1.4.2.tar"],
    version = "1.4.2",
)

mix_repository_metadata(
    name = "repository-policy",
)

mix_hex_metadata(
    name = "registry-metadata",
    package = "telemetry",
    public_key = "-----BEGIN PUBLIC KEY-----\nMIIBIjANBgkqhkiG9w0BAQEFAAOCAQ8AMIIBCgKCAQEApqREcFDt5vV21JVe2QNB\nEdvzk6w36aNFhVGWN5toNJRjRJ6m4hIuG4KaXtDWVLjnvct6MYMfqhC79HAGwyF+\nIqR6Q6a5bbFSsImgBJwz1oadoVKD6ZNetAuCIK84cjMrEFRkELtEIPNHblCzUkkM\n3rS9+DPlnfG8hBvGi6tvQIuZmXGCxF/73hU0/MyGhbmEjIKRtG6b0sJYKelRLTPW\nXgK7s5pESgiwf2YC/2MGDXjAJfpfCd0RpLdvd4eRiXtVlE9qO9bND94E7PgQ/xqZ\nJ1i2xWFndWa6nfFnRxZmCStCOZWYYPlaxr+FZceFbpMwzTNs4g3d4tLNUcbKAIH4\n0wIDAQAB\n-----END PUBLIC KEY-----\n",
    url = "https://repo.hex.pm",
)

mix_source_metadata(
    name = "manifest-metadata",
    srcs = ["package/**/*"],
    source_root = "package",
)

mix_resolved_dependencies(
    name = "proposed-lock",
    destination = "mix.lock",
    lock_exists = False,
    lock_text = "%{}\n",
    previous_text = "",
)

workspace(
    projects = [".", "package"],
)
