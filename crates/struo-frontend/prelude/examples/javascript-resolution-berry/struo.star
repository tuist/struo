javascript_dependencies(
    name = "dependencies",
    berry_yarn = ".struo/tools/node_modules/@yarnpkg/cli-dist/bin/yarn.js",
    lockfile = "yarn.lock",
    metadata_generation = "example-1",
    resolution = "update",
)

javascript_berry_package(
    name = "archive",
    berry_yarn = ".struo/tools/node_modules/@yarnpkg/cli-dist/bin/yarn.js",
    integrity = "sha512-Wu1VHeILBK8KAWJUAiSZQX94GmOE45Rg6/538fKwiloUu21KncEkYGPqob2oSZ5mUT73vLGrHQjKw3KMPwfDzg==",
    locator = "is-number@npm:6.0.0",
    url = "https://registry.npmjs.org/is-number/-/is-number-6.0.0.tgz",
    version = "6.0.0",
    attrs = {"name": "is-number"},
)
