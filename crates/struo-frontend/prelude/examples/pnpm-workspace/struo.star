pnpm_workspace(
    name = "pnpm",
    build_outputs = {
        "consumer": ["packages/consumer/out.txt"],
        "provider": ["packages/provider/out.txt", "packages/provider/cli.cjs"],
    },
    test_builds = {"consumer": ["provider__build"]},
)
