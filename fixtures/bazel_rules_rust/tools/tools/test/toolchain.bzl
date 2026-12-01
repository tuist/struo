def _implementation(_ctx):
    return [platform_common.ToolchainInfo()]

test_toolchain = rule(implementation = _implementation)
