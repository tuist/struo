load("rules/listing.star", "listing")

def targets():
    package(default_visibility = ["//visibility:private"])

    filegroup(
        name = "data_files",
        srcs = glob(["data/**"]),
    )

    listing(name = "listing")

    listing(name = "listing")
