def _xcrun_provider_impl(ctx):
    return {}

xcrun_provider = target_kind(
    docs = "Select the workspace's xcrun wrapper.",
    tools = [tool("xcrun-wrapper", executables = ["xcrun"])],
    impl = _xcrun_provider_impl,
)
