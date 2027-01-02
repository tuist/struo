# Generic host primitives provided by Rust:
#   host_arch()                -> "arm64" | "x86_64" | ...
#   host_os()                  -> "macos" | "linux" | ...
#   host_which(name)           -> absolute path to a binary on PATH, or fails
#   host_command(argv)         -> stdout string; fails on non-zero exit
#   glob(patterns)             -> sorted, deduplicated workspace-relative file paths
#                                 matching the patterns under the active package
#   declare_output(name)       -> workspace-relative output path under the active build_dir
#   run_action(argv=..., inputs=..., outputs=..., env={}, cacheable=True, toolchain_identity=None, identifier=None)
#
# Each impl receives a `ctx` dict built by the Rust analysis pass with:
#   ctx["label"]      -> {"package", "name", "id"}
#   ctx["attr"]       -> typed attribute dict
#   ctx["srcs"]       -> raw glob patterns declared on the target (impl calls glob() to expand)
#   ctx["deps"]       -> list of provider records returned by analyzed deps
#   ctx["build_dir"]  -> workspace-relative output directory for this target
#   ctx["verb"] -> active verb requested by the executor ("build", "test", "metadata")
#
# The impl returns a provider dict. Conventional keys downstream target kinds read:
#   "swiftmodule_dir" -> directory holding the .swiftmodule (added to -I by consumers)
#   "transitive_swiftmodule_inputs" -> exact module artifacts consumed by compilers
#   "archive"         -> workspace-relative path to the .a archive

# Apple-specific helpers implemented in starlark on top of the generic
# primitives. Everything platform-specific (SDK names, triple format,
# xcrun resolution, file-extension filtering) lives here, not in Rust.

def _apple_sdk_name(platform, sdk_variant):
    # macOS doesn't ship a simulator SDK; the variant is ignored.
    if platform == "macos" or platform == "macosx":
        return "macosx"
    # For every other platform pick the device SDK or the simulator
    # SDK based on `sdk_variant`. Defaulting to simulator preserves
    # the previous behavior for manifests that don't set it.
    if platform == "ios":
        if sdk_variant == "device":
            return "iphoneos"
        return "iphonesimulator"
    if platform == "tvos":
        if sdk_variant == "device":
            return "appletvos"
        return "appletvsimulator"
    if platform == "watchos":
        if sdk_variant == "device":
            return "watchos"
        return "watchsimulator"
    if platform == "visionos" or platform == "xros":
        if sdk_variant == "device":
            return "xros"
        return "xrsimulator"
    fail("unsupported apple platform `" + platform + "`")

def _apple_triple_os(platform):
    if platform == "macos" or platform == "macosx":
        return "macosx"
    if platform == "ios":
        return "ios"
    if platform == "tvos":
        return "tvos"
    if platform == "watchos":
        return "watchos"
    if platform == "visionos" or platform == "xros":
        return "xros"
    return platform

def _apple_triple_suffix(platform, sdk_variant):
    # macOS has no simulator. Device variants on other platforms render
    # an empty suffix; simulators keep the `-simulator` tag swiftc
    # expects.
    if platform == "macos" or platform == "macosx":
        return ""
    if sdk_variant == "device":
        return ""
    return "-simulator"

def _apple_action_metadata(triple, platform, sdk_variant, arch, usage = "product"):
    name = "Mac Catalyst" if triple.endswith("-macabi") else {"ios": "iOS", "macos": "macOS", "macosx": "macOS", "tvos": "tvOS", "watchos": "watchOS", "visionos": "visionOS", "xros": "visionOS"}.get(platform, platform)
    label = name + (" Simulator" if sdk_variant == "simulator" and name not in ["macOS", "Mac Catalyst"] else "") + " · " + arch
    return _action_metadata(platforms = [_action_platform("apple", triple, label, usage)])

def _apple_triple(platform, minimum_os, sdk_variant, arch, mac_catalyst):
    # Mac Catalyst surfaces as `<arch>-apple-ios<minOS>-macabi` no
    # matter which platform the manifest set; the iOS triple is what
    # swiftc and clang expect for the iOSMac variant of macOS.
    if mac_catalyst:
        return arch + "-apple-ios" + minimum_os + "-macabi"
    triple_os = _apple_triple_os(platform)
    suffix = _apple_triple_suffix(platform, sdk_variant)
    return arch + "-apple-" + triple_os + minimum_os + suffix

def _apple_swiftmodule_triple(platform, sdk_variant, arch, mac_catalyst):
    if not mac_catalyst and (platform == "macos" or platform == "macosx"):
        return arch + "-apple-macos"
    return _apple_triple(platform, "", sdk_variant, arch, mac_catalyst)

def _apple_swift_module_sidecars(swiftmodule):
    suffix = ".swiftmodule"
    if not _ends_with(swiftmodule, suffix):
        fail("Swift module output must end with `.swiftmodule`: " + swiftmodule)
    stem = swiftmodule[:len(swiftmodule) - len(suffix)]
    return [
        stem + ".abi.json",
    ]

def _developer_env(xcode_developer_dir):
    # Swift's standard-library hashing is randomly seeded unless this is set.
    # Keeping the seed stable prevents that process-local random value leaking
    # into emitted compiler artifacts, which makes cached outputs reusable.
    env = {"SWIFT_DETERMINISTIC_HASHING": "1"}
    if xcode_developer_dir:
        env["DEVELOPER_DIR"] = xcode_developer_dir
    return env

def _apple_reproducible_link_flags():
    # Matches swift-build's default LD_DETERMINISTIC_MODE. Without it, the
    # `-O0` the Swift driver forwards for `-Onone` makes ld write a random
    # LC_UUID, so every debug link produces a different binary.
    # `-oso_prefix` strips the execution root from the object paths that debug
    # maps record, as apple_support's `oso_prefix_is_pwd` does.
    if _apple_execution_os() == "macos":
        return ["-Xlinker", "-reproducible", "-Xlinker", "-oso_prefix", "-Xlinker", execution_path("") + "/"]
    return []

def _apple_clang_debug_prefix_flags():
    # The Clang counterpart of the Swift compile mapping in
    # `_apple_swift_action`: debug info records execution-root-relative paths.
    return ["-fdebug-prefix-map=" + execution_path("") + "=.", "-ffile-compilation-dir=."]

def _apple_linker_dir(xcode_developer_dir, env):
    # A Swift toolchain installed next to Xcode rather than inside it ships a
    # compiler but no linker, and the compiler locates `ld` by searching the
    # environment. Actions run with an environment Struo controls, so the
    # directory holding the linker has to be resolved and passed explicitly.
    if xcode_developer_dir:
        return xcode_developer_dir + "/" + _XCTOOLCHAIN_BIN_REL
    return _parent_dir(host_command([host_which("xcrun"), "--find", "ld"], env = env).strip())

def _apple_compiler_env(xcode_developer_dir, env, sdk_path):
    action_env = dict(env)
    action_env["PATH"] = _apple_linker_dir(xcode_developer_dir, env) + ":/usr/bin:/bin"
    # Swift's link driver needs SDKROOT even when the frontend receives -sdk.
    action_env["SDKROOT"] = sdk_path
    return action_env

# When a target sets `xcode_developer_dir`, the build resolves tools and
# SDK paths directly from the layout under that directory rather than
# shelling out to `xcrun`. The xcrun fallback still applies when no
# developer dir is configured.
_XCTOOLCHAIN_BIN_REL = "Toolchains/XcodeDefault.xctoolchain/usr/bin"

_SDK_PATH_REL = {
    "macosx": "Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk",
    "iphoneos": "Platforms/iPhoneOS.platform/Developer/SDKs/iPhoneOS.sdk",
    "iphonesimulator": "Platforms/iPhoneSimulator.platform/Developer/SDKs/iPhoneSimulator.sdk",
    "appletvos": "Platforms/AppleTVOS.platform/Developer/SDKs/AppleTVOS.sdk",
    "appletvsimulator": "Platforms/AppleTVSimulator.platform/Developer/SDKs/AppleTVSimulator.sdk",
    "watchos": "Platforms/WatchOS.platform/Developer/SDKs/WatchOS.sdk",
    "watchsimulator": "Platforms/WatchSimulator.platform/Developer/SDKs/WatchSimulator.sdk",
    "xros": "Platforms/XROS.platform/Developer/SDKs/XROS.sdk",
    "xrsimulator": "Platforms/XRSimulator.platform/Developer/SDKs/XRSimulator.sdk",
}

_PLATFORM_PATH_REL = {
    "macosx": "Platforms/MacOSX.platform",
    "iphoneos": "Platforms/iPhoneOS.platform",
    "iphonesimulator": "Platforms/iPhoneSimulator.platform",
    "appletvos": "Platforms/AppleTVOS.platform",
    "appletvsimulator": "Platforms/AppleTVSimulator.platform",
    "watchos": "Platforms/WatchOS.platform",
    "watchsimulator": "Platforms/WatchSimulator.platform",
    "xros": "Platforms/XROS.platform",
    "xrsimulator": "Platforms/XRSimulator.platform",
}

def _developer_sdk_path(xcode_developer_dir, sdk_name):
    rel = _SDK_PATH_REL.get(sdk_name)
    if not rel:
        fail("no SDK layout entry for `" + sdk_name + "`; add it to _SDK_PATH_REL")
    return xcode_developer_dir + "/" + rel

def _developer_platform_path(xcode_developer_dir, sdk_name):
    rel = _PLATFORM_PATH_REL.get(sdk_name)
    if not rel:
        fail("no platform layout entry for `" + sdk_name + "`; add it to _PLATFORM_PATH_REL")
    return xcode_developer_dir + "/" + rel

def _xctoolchain_bin(xcode_developer_dir, name):
    return xcode_developer_dir + "/" + _XCTOOLCHAIN_BIN_REL + "/" + name

# Resolves a build tool and the active SDK path to absolute file paths.
# Returns a dict so the action helper can invoke the tool directly
# (`[tool_path, ...flags]`) instead of going through `xcrun --sdk X
# <tool>`. Direct mode skips `xcrun` entirely; the fallback still uses
# `xcrun --find` / `--show-sdk-path` for discovery but the cached
# action argv contains only the resolved tool path.
def _resolve_swiftc(platform, sdk_variant, xcode_developer_dir):
    if _apple_execution_os() == "linux":
        return _apple_linux_swiftc(platform, sdk_variant, xcode_developer_dir)
    facts = _apple_xcode_facts()
    if facts:
        sdk = _apple_sdk_name(platform, sdk_variant)
        sdk_path = _apple_facts_sdk_path(facts, sdk)
        swiftc_path = _apple_facts_tool(facts, "swiftc")
        action_env = _apple_facts_compiler_env(facts, sdk_path)
        return {
            "argv": [swiftc_path, "-disable-sandbox", "-sdk", sdk_path],
            "swiftc_path": swiftc_path,
            "sdk_name": sdk,
            "sdk_path": sdk_path,
            # The requirement keys the action on the installation itself.
            "identity": "struo.apple.swiftc.facts.v1\x00" + swiftc_path,
            "env": action_env,
            "toolchain": _apple_facts_use(facts, [sdk]),
        }
    sdk = _apple_sdk_name(platform, sdk_variant)
    env = _developer_env(xcode_developer_dir)
    if xcode_developer_dir:
        swiftc_path = _xctoolchain_bin(xcode_developer_dir, "swiftc")
        sdk_path = _developer_sdk_path(xcode_developer_dir, sdk)
    else:
        xcrun = host_which("xcrun")
        swiftc_path = host_command([xcrun, "--sdk", sdk, "--find", "swiftc"], env = env).strip()
        sdk_path = host_command([xcrun, "--sdk", sdk, "--show-sdk-path"], env = env).strip()
    version = host_command([swiftc_path, "--version"], env = env).strip()
    action_env = _apple_compiler_env(xcode_developer_dir, env, sdk_path)
    # Identity folds in the developer dir override so different Xcode
    # installations partition the action cache cleanly.
    identity = "struo.apple.swiftc.v1\x00" + swiftc_path + "\x00" + version + "\x00" + (xcode_developer_dir or "") + "\x00" + action_env["PATH"]
    return {
        # Struo supplies the outer action sandbox. Disabling Swift's nested
        # subprocess sandbox lets compiler plugins run inside that same policy
        # instead of failing when Seatbelt rejects a second sandbox profile.
        "argv": [swiftc_path, "-disable-sandbox", "-sdk", sdk_path],
        "swiftc_path": swiftc_path,
        "sdk_name": sdk,
        "sdk_path": sdk_path,
        "identity": identity,
        "env": action_env,
    }

def _filter_swift_sources(paths):
    return _filter_by_extensions(paths, [".swift"])

def _filter_objc_sources(paths):
    return _filter_by_extensions(paths, [".m", ".mm"])

def _apple_clang_language(attrs, src, default):
    return (attrs.get("per_source_language") or {}).get(src) or default

def _filter_c_sources(paths):
    return _filter_by_extensions(paths, [".c"])

def _filter_cxx_sources(paths):
    return _filter_by_extensions(paths, [".cc", ".cpp", ".cxx"])

def _filter_assembly_sources(paths):
    return _filter_by_extensions(paths, [".s", ".S"])

def _resolve_clang(platform, sdk_variant, xcode_developer_dir):
    if _apple_execution_os() == "linux":
        return _apple_linux_clang(platform, sdk_variant, xcode_developer_dir)
    facts = _apple_xcode_facts()
    if facts:
        sdk = _apple_sdk_name(platform, sdk_variant)
        sdk_path = _apple_facts_sdk_path(facts, sdk)
        clang_path = _apple_facts_tool(facts, "clang")
        return {
            "clang_path": clang_path,
            "clangxx_path": _apple_facts_tool(facts, "clang++"),
            "sdk_name": sdk,
            "sdk_path": sdk_path,
            "identity": "struo.apple.clang.facts.v1\x00" + clang_path,
            "env": _apple_facts_compiler_env(facts, sdk_path),
            "toolchain": _apple_facts_use(facts, [sdk]),
        }
    sdk = _apple_sdk_name(platform, sdk_variant)
    env = _developer_env(xcode_developer_dir)
    if xcode_developer_dir:
        clang_path = _xctoolchain_bin(xcode_developer_dir, "clang")
        clangxx_path = _xctoolchain_bin(xcode_developer_dir, "clang++")
        sdk_path = _developer_sdk_path(xcode_developer_dir, sdk)
    else:
        xcrun = host_which("xcrun")
        clang_path = host_command([xcrun, "--sdk", sdk, "--find", "clang"], env = env).strip()
        clangxx_path = host_command([xcrun, "--sdk", sdk, "--find", "clang++"], env = env).strip()
        sdk_path = host_command([xcrun, "--sdk", sdk, "--show-sdk-path"], env = env).strip()
    version = host_command([clang_path, "--version"], env = env).strip()
    action_env = _apple_compiler_env(xcode_developer_dir, env, sdk_path)
    identity = "struo.apple.clang.v1\x00" + clang_path + "\x00" + version + "\x00" + (xcode_developer_dir or "") + "\x00" + action_env["PATH"]
    return {
        "clang_path": clang_path,
        "clangxx_path": clangxx_path,
        "sdk_name": sdk,
        "sdk_path": sdk_path,
        "identity": identity,
        "env": action_env,
    }

def _resolve_libtool(platform, sdk_variant, xcode_developer_dir):
    if _apple_execution_os() == "linux":
        return _apple_linux_tool("libtool", platform, sdk_variant, xcode_developer_dir)
    facts = _apple_xcode_facts()
    if facts:
        path = _apple_facts_tool(facts, "libtool")
        return {"argv": [path, "-D"], "libtool_path": path, "identity": "struo.apple.libtool.facts.v1\x00" + path, "env": _developer_env(""), "toolchain": _apple_facts_use(facts, [])}
    sdk = _apple_sdk_name(platform, sdk_variant)
    env = _developer_env(xcode_developer_dir)
    if xcode_developer_dir:
        libtool_path = _xctoolchain_bin(xcode_developer_dir, "libtool")
    else:
        xcrun = host_which("xcrun")
        libtool_path = host_command([xcrun, "--sdk", sdk, "--find", "libtool"], env = env).strip()
    identity = "struo.apple.libtool.v1\x00" + libtool_path + "\x00" + (xcode_developer_dir or "")
    return {
        "argv": [libtool_path, "-D"],
        "libtool_path": libtool_path,
        "identity": identity,
        "env": env,
    }

def _resolve_lipo(platform, sdk_variant, xcode_developer_dir):
    if _apple_execution_os() == "linux":
        return _apple_linux_tool("lipo", platform, sdk_variant, xcode_developer_dir)
    facts = _apple_xcode_facts()
    if facts:
        path = _apple_facts_tool(facts, "lipo")
        return {"argv": [path], "lipo_path": path, "identity": "struo.apple.lipo.facts.v1\x00" + path, "env": _developer_env(""), "toolchain": _apple_facts_use(facts, [])}
    sdk = _apple_sdk_name(platform, sdk_variant)
    env = _developer_env(xcode_developer_dir)
    if xcode_developer_dir:
        lipo_path = _xctoolchain_bin(xcode_developer_dir, "lipo")
    else:
        xcrun = host_which("xcrun")
        lipo_path = host_command([xcrun, "--sdk", sdk, "--find", "lipo"], env = env).strip()
    identity = "struo.apple.lipo.v1\x00" + lipo_path + "\x00" + (xcode_developer_dir or "")
    return {
        "argv": [lipo_path],
        "lipo_path": lipo_path,
        "identity": identity,
        "env": env,
    }

def _resolve_codesign(xcode_developer_dir):
    worker = _apple_execution_toolchain()
    if worker:
        return {"codesign_path": _apple_worker_program("rcodesign"), "backend": "rcodesign", "identity": _apple_worker_identity(), "env": dict(worker.get("env") or {}, PATH = worker["tools"] + ":" + worker["bin"] + ":/usr/bin:/bin")}
    if _apple_xcode_facts():
        # codesign ships with macOS, not Xcode, so the instance does not cover it.
        return {"codesign_path": "/usr/bin/codesign", "identity": "struo.apple.codesign.system.v1", "env": _developer_env("")}
    if host_os() == "linux":
        path = host_which("rcodesign")
        return {
            "codesign_path": path,
            "backend": "rcodesign",
            "identity": "struo.apple.rcodesign.v1\x00" + path + "\x00" + host_file_sha256(path),
            "env": {"PATH": "/usr/bin:/bin"},
        }
    env = _developer_env(xcode_developer_dir)
    # codesign is a system tool, not a toolchain binary under
    # DEVELOPER_DIR. Resolve it through xcrun so signing does not
    # depend on a shell search path replacement.
    xcrun = host_which("xcrun")
    codesign_path = host_command([xcrun, "--find", "codesign"], env = env).strip()
    identity = "struo.apple.codesign.v1\x00" + codesign_path + "\x00" + (xcode_developer_dir or "")
    return {
        "codesign_path": codesign_path,
        "identity": identity,
        "env": env,
    }

def _resolve_derq(xcode_developer_dir):
    if _apple_execution_toolchain():
        fail("DER entitlement processing is not supported by the Linux execution toolchain; use ad-hoc signing without DER entitlements")
    if _apple_xcode_facts():
        return {"path": "/usr/bin/derq", "identity": "struo.apple.derq.system.v1", "env": _developer_env("")}
    env = _developer_env(xcode_developer_dir)
    xcrun = host_which("xcrun")
    path = host_command([xcrun, "--find", "derq"], env = env).strip()
    return {
        "path": path,
        "identity": "struo.apple.derq.v1\x00" + path + "\x00" + (xcode_developer_dir or ""),
        "env": env,
    }

def _apple_actool_paths(paths):
    # actool forwards work to a long-lived agent that resolves relative paths
    # against its own launch directory, so spell paths from the execution root.
    return [execution_path(path) if path and not path.startswith("/") else path for path in paths]

def _resolve_actool(xcode_developer_dir):
    if _apple_execution_os() == "linux":
        return _apple_linux_resource_tool("actool", xcode_developer_dir)
    facts = _apple_xcode_facts()
    if facts:
        path = _apple_facts_tool(facts, "actool", developer = True)
        return {"actool_path": path, "identity": "struo.apple.actool.facts.v1\x00" + path, "env": _developer_env(""), "toolchain": _apple_facts_use(facts)}
    env = _developer_env(xcode_developer_dir)
    xcrun = host_which("xcrun")
    actool_path = host_command([xcrun, "--find", "actool"], env = env).strip()
    identity = "struo.apple.actool.v1\x00" + actool_path + "\x00" + (xcode_developer_dir or "")
    return {
        "actool_path": actool_path,
        "identity": identity,
        "env": env,
    }

def _resolve_momc(xcode_developer_dir):
    if _apple_execution_os() == "linux":
        return _apple_linux_resource_tool("momc", xcode_developer_dir)
    facts = _apple_xcode_facts()
    if facts:
        path = _apple_facts_tool(facts, "momc", developer = True)
        return {"path": path, "identity": "struo.apple.momc.facts.v1\x00" + path, "env": _developer_env(""), "toolchain": _apple_facts_use(facts)}
    env = _developer_env(xcode_developer_dir)
    xcrun = host_which("xcrun")
    path = host_command([xcrun, "--find", "momc"], env = env).strip()
    return {"path": path, "env": env, "identity": "struo.apple.momc.v1\x00" + path + "\x00" + (xcode_developer_dir or "")}

def _resolve_ibtool(xcode_developer_dir):
    if _apple_execution_os() == "linux":
        return _apple_linux_resource_tool("ibtool", xcode_developer_dir)
    facts = _apple_xcode_facts()
    if facts:
        path = _apple_facts_tool(facts, "ibtool", developer = True)
        return {"path": path, "identity": "struo.apple.ibtool.facts.v1\x00" + path, "env": _developer_env(""), "toolchain": _apple_facts_use(facts)}
    env = _developer_env(xcode_developer_dir)
    if xcode_developer_dir:
        path = xcode_developer_dir + "/usr/bin/ibtool"
    else:
        path = host_command([host_which("xcrun"), "--find", "ibtool"], env = env).strip()
    version = host_command([path, "--version"], env = env).strip()
    return {"path": path, "env": env, "identity": "struo.apple.ibtool.v1\x00" + path + "\x00" + version + "\x00" + (xcode_developer_dir or "")}

def _resolve_intentbuilderc(xcode_developer_dir):
    if _apple_execution_os() == "linux":
        fail("Intent definition code generation requires macOS; provide generated sources when building on Linux")
    facts = _apple_xcode_facts()
    if facts:
        path = _apple_facts_tool(facts, "intentbuilderc", developer = True)
        return {"path": path, "identity": "struo.apple.intentbuilderc.facts.v1\x00" + path, "env": _developer_env(""), "toolchain": _apple_facts_use(facts)}
    env = _developer_env(xcode_developer_dir)
    xcrun = host_which("xcrun")
    path = host_command([xcrun, "--find", "intentbuilderc"], env = env).strip()
    return {"path": path, "env": env, "identity": "struo.apple.intentbuilderc.v1\x00" + path + "\x00" + (xcode_developer_dir or "")}

def _resolve_xcstringstool(xcode_developer_dir):
    if _apple_execution_os() == "linux":
        fail("String catalog compilation requires Xcode on macOS")
    facts = _apple_xcode_facts()
    if facts:
        path = _apple_facts_tool(facts, "xcstringstool", developer = True)
        return {"path": path, "identity": "struo.apple.xcstringstool.facts.v1\x00" + path, "env": _developer_env(""), "toolchain": _apple_facts_use(facts)}
    env = _developer_env(xcode_developer_dir)
    path = host_command([host_which("xcrun"), "--find", "xcstringstool"], env = env).strip()
    return {"path": path, "env": env, "identity": "struo.apple.xcstringstool.v1\x00" + path + "\x00" + host_file_sha256(path)}

def _resolve_osacompile(xcode_developer_dir):
    if _apple_execution_os() == "linux":
        fail("AppleScript compilation requires macOS")
    if _apple_xcode_facts():
        return {"path": "/usr/bin/osacompile", "identity": "struo.apple.osacompile.system.v1", "env": _developer_env("")}
    env = _developer_env(xcode_developer_dir)
    path = host_command([host_which("xcrun"), "--find", "osacompile"], env = env).strip()
    return {"path": path, "env": env, "identity": "struo.apple.osacompile.v1\x00" + path + "\x00" + host_file_sha256(path)}

def _resolve_metal(platform, sdk_variant, xcode_developer_dir, label_id):
    if _apple_execution_os() == "linux" or _apple_xcode_facts():
        fail(label_id + ": compiling Metal shaders requires an installed Xcode with its Metal toolchain on the macOS host")
    env = _developer_env(xcode_developer_dir)
    xcrun = host_which("xcrun")
    sdk_name = _apple_sdk_name(platform, sdk_variant)
    path = host_command([xcrun, "--sdk", sdk_name, "--find", "metal"], env = env, check = False).strip()
    version = host_command([path, "--version"], env = env, check = False, merge_stderr = True).strip().split("\n")[0] if path else ""
    if "metal version" not in version.lower():
        fail(label_id + ": compiling Metal shaders requires Xcode's Metal toolchain, which is not installed; run `xcodebuild -downloadComponent MetalToolchain`")
    sdk_path = host_command([xcrun, "--sdk", sdk_name, "--show-sdk-path"], env = env).strip()
    # The Metal toolchain is a cryptex mounted under a random directory name,
    # so actions call it through xcrun and key on its version. Debug info
    # records the headers it includes from that mount; mapping both spellings
    # of it keeps debug output identical across machines, at the cost of debug
    # compile keys naming the mount.
    spellings = []
    if path.endswith("/usr/bin/metal"):
        toolchain = path[:-len("/usr/bin/metal")]
        spellings = [toolchain]
        if toolchain.startswith("/var/"):
            spellings.append("/private" + toolchain)
    return {
        "argv": [xcrun, "--sdk", sdk_name, "metal"],
        "sdk_path": sdk_path,
        "env": env,
        "identity": "struo.apple.metal.v1\x00" + version + "\x00" + sdk_path,
        "debug_prefix_flags": ["-fdebug-prefix-map=" + spelling + "=/Metal.xctoolchain" for spelling in spellings],
    }

def _apple_compile_metal_library(ctx, attrs, sources, platform, sdk_variant, minimum_os, xcode_developer_dir, destination, header_inputs, identifier):
    # Like Xcode's Metal compiler phase: each source compiles to AIR, and the
    # AIR files link into one library the bundle loads as its default library.
    if not sources:
        return []
    metal = _resolve_metal(platform, sdk_variant, xcode_developer_dir, ctx["label"]["id"])
    target = _apple_triple(platform, minimum_os, sdk_variant, "air64", attrs.get("mac_catalyst") or False)
    flags = attrs.get("metal_flags") or []
    # Only debug info records the toolchain's mount, so builds without it keep
    # keys that do not name the mount. The last -g flag decides.
    debug_flags = [flag for flag in flags if flag.startswith("-g")]
    if debug_flags and debug_flags[-1] != "-g0":
        flags = metal["debug_prefix_flags"] + flags
    flags = _apple_clang_debug_prefix_flags() + flags
    header_dirs = [_parent_dir(source) or "." for source in sources if not source.startswith("/")]
    header_dirs += [_package_relative(ctx, header_dir) for header_dir in attrs.get("metal_header_dirs") or []]
    header_inputs = _unique(header_inputs + _apple_header_inputs(ctx, attrs, _unique(header_dirs)))
    air_files = []
    for index, source in enumerate(sources):
        air = declare_output("Intermediates/Metal/" + str(index) + "-" + _basename(source)[:-len(".metal")] + ".air")
        run_action(
            display_name = "Compile " + source,
            source_files = _action_source_files([source]),
            cacheable = not attrs.get("_untracked_header_links"),
            argv = metal["argv"] + ["-c", "-target", target] + flags + ["-isysroot", metal["sdk_path"], "-o", execution_path(air), source],
            inputs = _unique([source] + header_inputs),
            outputs = [air],
            env = metal["env"],
            toolchain_identity = metal["identity"],
            depends_on_prior_actions = False,
            intermediate = True,
            identifier = identifier + "_compile_" + str(index),
        )
        air_files.append(air)
    library = declare_output(destination + "/" + (attrs.get("metal_library_name") or "default") + ".metallib")
    run_action(
        display_name = "Link Metal library · " + ctx["label"]["name"],
        argv = metal["argv"] + ["-target", target, "-o", execution_path(library)] + [execution_path(air) for air in air_files],
        inputs = air_files,
        outputs = [library],
        env = metal["env"],
        toolchain_identity = metal["identity"],
        depends_on_prior_actions = False,
        identifier = identifier + "_link",
    )
    return [library]

def _apple_actool_platform(platform, sdk_variant):
    device = sdk_variant == "device"
    if platform == "macos" or platform == "macosx":
        return "macosx"
    if platform == "tvos":
        return "appletvos" if device else "appletvsimulator"
    if platform == "watchos":
        return "watchos" if device else "watchsimulator"
    if platform == "visionos":
        return "xros" if device else "xrsimulator"
    return "iphoneos" if device else "iphonesimulator"

def _apple_actool_target_devices(platform, families):
    if platform == "ios":
        return [family for family in families if family in ["iphone", "ipad"]]
    if platform == "tvos":
        return ["tv"]
    if platform == "watchos":
        return ["watch"]
    return []

def _resolve_apple_thinning_tools(xcode_developer_dir):
    if _apple_execution_os() == "linux":
        fail("Apple app thinning requires Xcode on macOS; build the application bundle on Linux without apple_thinned_package")
    facts = _apple_xcode_facts()
    if facts:
        # ruby, zip and codesign ship with macOS, not Xcode.
        path = _apple_facts_toolchain_bin(facts) + ":/usr/bin:/bin"
        return {
            "ruby": "/usr/bin/ruby",
            "ipatool": _apple_facts_tool(facts, "ipatool", developer = True),
            "zip": "/usr/bin/zip",
            "codesign": "/usr/bin/codesign",
            # The record's evidence covers each SDK, not these directories, so
            # the adapter finds them in the developer directory the guard sets.
            "toolchain_dir": facts["record"]["default_toolchain"] + "/usr",
            "platforms_dir": "Platforms",
            "identity": "struo.apple.thinning.facts.v1\x00" + facts["evidence"]["_installation"] + "\x00" + path,
            "env": {"PATH": path, "LANG": "C", "LC_ALL": "C", "TZ": "UTC"},
            "toolchain": _apple_facts_use(facts),
        }
    env = _developer_env(xcode_developer_dir)
    xcrun = host_which("xcrun")
    if xcode_developer_dir:
        developer_dir = xcode_developer_dir
        ipatool = developer_dir + "/usr/bin/ipatool"
        xcodebuild = developer_dir + "/usr/bin/xcodebuild"
    else:
        ipatool = host_command([xcrun, "--find", "ipatool"], env = env).strip()
        suffix = "/usr/bin/ipatool"
        if not _ends_with(ipatool, suffix):
            fail("unable to derive the Xcode developer directory from ipatool at " + ipatool)
        developer_dir = ipatool[:len(ipatool) - len(suffix)]
        xcodebuild = host_command([xcrun, "--find", "xcodebuild"], env = env).strip()
    ruby = host_which("ruby")
    zip = host_which("zip")
    codesign = _resolve_codesign(developer_dir)
    xcode_version = host_command([xcodebuild, "-version"], env = env).strip()
    ruby_version = host_command([ruby, "--version"]).strip()
    zip_version = host_command([zip, "-v"]).strip()
    action_env = dict(env)
    action_path = developer_dir + "/Toolchains/XcodeDefault.xctoolchain/usr/bin:/usr/bin:/bin"
    action_env["PATH"] = action_path
    action_env["LANG"] = "C"
    action_env["LC_ALL"] = "C"
    action_env["TZ"] = "UTC"
    identity = "\x00".join([
        "struo.apple.thinning.v1",
        developer_dir,
        ipatool,
        xcode_version,
        ruby,
        ruby_version,
        zip,
        zip_version,
        codesign["codesign_path"],
        action_path,
    ])
    return {
        "ruby": ruby,
        "ipatool": ipatool,
        "zip": zip,
        "codesign": codesign["codesign_path"],
        "toolchain_dir": developer_dir + "/Toolchains/XcodeDefault.xctoolchain/usr",
        "platforms_dir": developer_dir + "/Platforms",
        "identity": identity,
        "env": action_env,
    }

def _swift_toolchain_dir(swiftc_path):
    suffix = "/usr/bin/swiftc"
    if not _ends_with(swiftc_path, suffix):
        fail("unable to derive Swift toolchain path from swiftc at " + swiftc_path)
    return swiftc_path[:len(swiftc_path) - len(suffix)]

# The platform directory that holds `swiftc`'s SDK, such as
# `iPhoneSimulator.platform`, where XCTest and Swift Testing live.
def _apple_sdk_platform_path(swiftc):
    facts = _apple_xcode_facts() if swiftc.get("toolchain") else None
    if facts:
        return _apple_facts_text(facts, _apple_facts_sdk(facts, swiftc["sdk_name"])[0])
    return host_command([host_which("xcrun"), "--sdk", swiftc["sdk_name"], "--show-sdk-platform-path"], env = swiftc["env"]).strip()

def _swift_testing_macros_plugin(swiftc_path):
    return _swift_toolchain_dir(swiftc_path) + "/usr/lib/swift/host/plugins/testing/libTestingMacros.dylib"

def _apple_swift_testing_compile_flags(testing_library_dir, testing_framework_dir, testing_macros_plugin):
    if testing_library_dir:
        return ["-I", testing_library_dir, "-load-plugin-library", testing_macros_plugin]
    return ["-F", testing_framework_dir, "-framework", "Testing", "-load-plugin-library", testing_macros_plugin]

def _apple_swift_testing_link_flags(testing_library_dir):
    # The compiler's own Swift Testing library is a dynamic library resolved
    # through an rpath rather than a framework the platform already exposes.
    if not testing_library_dir:
        return ["-framework", "Testing"]
    return ["-L", testing_library_dir, "-lTesting", "-Xlinker", "-rpath", "-Xlinker", testing_library_dir]

def _apple_swift_testing_entry_point_source():
    # A loadable test bundle has no entry point of its own, so the only way to
    # reach the testing library is through whatever host loads the bundle, and
    # that host decides what gets reported. Swift Package Manager answers this
    # by compiling an entry point into the bundle: it stays loadable by
    # `xctest`, which finds XCTest cases through the Objective-C runtime and
    # ignores `main`, while a caller that wants the testing library's own
    # structured output loads the bundle and calls `main` instead.
    #
    # Struo goes one step further and normalizes that output here, in the
    # process that produced it, rather than re-deriving outcomes from console
    # text. The testing library writes its event stream to the path Struo names,
    # and this turns those records into normalized results.
    return """#if canImport(Testing)
import Testing
#endif
import Foundation

enum StruoTestReport {
    struct Case {
        var name: String
        var suite: String
        var file: String
        var status: String
    }

    static let quote = String(UnicodeScalar(34))
    static let backslash = String(UnicodeScalar(92))

    static func environmentPath(_ name: String) -> String? {
        guard let value = ProcessInfo.processInfo.environment[name], !value.isEmpty else {
            return nil
        }
        return value
    }

    static func records(at path: String) -> [[String: Any]] {
        guard let contents = try? String(contentsOfFile: path, encoding: .utf8) else {
            return []
        }
        return contents.components(separatedBy: .newlines).compactMap { line in
            guard let data = line.data(using: .utf8) else { return nil }
            return (try? JSONSerialization.jsonObject(with: data)) as? [String: Any]
        }
    }

    /// A test function's identifier is its suite's identifier followed by the
    /// function, so the enclosing suite is the longest suite identifier that
    /// prefixes it. A free function has no such suite and falls back to the
    /// name of the file that declares it.
    static func suiteName(forTest id: String, suites: [String: String], file: String) -> String {
        var best = ""
        for (suiteID, suiteName) in suites where id.hasPrefix(suiteID + "/") && !suiteName.isEmpty {
            if suiteID.count > best.count {
                best = suiteID
            }
        }
        if let name = suites[best], !name.isEmpty {
            return name
        }
        var stem = (file as NSString).lastPathComponent
        if stem.hasSuffix(".swift") {
            stem = String(stem.dropLast(6))
        }
        return stem
    }

    static func relativePath(_ path: String) -> String {
        let root = FileManager.default.currentDirectoryPath
        if !root.isEmpty, path.hasPrefix(root + "/") {
            return String(path.dropFirst(root.count + 1))
        }
        return path
    }

    static func quoted(_ value: String) -> String {
        var out = quote
        for scalar in value.unicodeScalars {
            if scalar.value == 34 {
                out += backslash + quote
            } else if scalar.value == 92 {
                out += backslash + backslash
            } else if scalar.value < 0x20 {
                out += backslash + "u" + String(format: "%04x", scalar.value)
            } else {
                out.unicodeScalars.append(scalar)
            }
        }
        return out + quote
    }

    static func jsonArray(_ value: String?) -> String {
        guard let value else { return "[]" }
        return "[" + quoted(value) + "]"
    }

    static func write(exitCode: CInt) {
        guard let resultsPath = environmentPath("STRUO_TEST_RESULTS"),
              let streamPath = environmentPath("STRUO_TEST_EVENT_STREAM") else {
            return
        }
        let target = environmentPath("STRUO_TEST_TARGET") ?? ""
        var suites: [String: String] = [:]
        var order: [String] = []
        var cases: [String: Case] = [:]

        for record in records(at: streamPath) {
            guard let payload = record["payload"] as? [String: Any],
                  let kind = payload["kind"] as? String else { continue }
            switch record["kind"] as? String {
            case "test":
                guard let id = payload["id"] as? String else { continue }
                if kind == "suite" {
                    suites[id] = payload["name"] as? String ?? ""
                } else if kind == "function" {
                    let location = payload["sourceLocation"] as? [String: Any] ?? [:]
                    let declared = location["_filePath"] as? String ?? location["filePath"] as? String ?? ""
                    var name = payload["name"] as? String ?? id
                    if name.hasSuffix("()") {
                        name = String(name.dropLast(2))
                    }
                    order.append(id)
                    // Nothing confirms a test ran until the stream says so. A
                    // test the run never reached stays without a verdict rather
                    // than being credited with an outcome it never produced.
                    cases[id] = Case(name: name, suite: "", file: relativePath(declared), status: "skipped")
                }
            case "event":
                guard let id = payload["testID"] as? String, var entry = cases[id] else { continue }
                switch kind {
                case "testStarted":
                    entry.status = "unknown"
                case "testSkipped":
                    entry.status = "skipped"
                case "testCancelled", "testCaseCancelled":
                    entry.status = "unknown"
                case "issueRecorded":
                    let issue = payload["issue"] as? [String: Any] ?? [:]
                    let isFailure = issue["isFailure"] as? Bool ?? true
                    let isKnown = issue["isKnown"] as? Bool ?? false
                    if isFailure && !isKnown {
                        entry.status = "failed"
                    }
                case "testEnded":
                    if entry.status == "unknown" {
                        entry.status = "passed"
                    }
                default:
                    break
                }
                cases[id] = entry
            default:
                break
            }
        }

        var encodedCases: [String] = []
        var passed = 0
        var failed = 0
        var skipped = 0
        for id in order {
            guard var entry = cases[id] else { continue }
            entry.suite = suiteName(forTest: id, suites: suites, file: entry.file)
            switch entry.status {
            case "passed": passed += 1
            case "failed": failed += 1
            case "skipped": skipped += 1
            default: break
            }
            var encoded = "{"
            encoded += quoted("id") + ":" + quoted(target + "::" + entry.suite + "/" + entry.name) + ","
            encoded += quoted("name") + ":" + quoted(entry.name) + ","
            encoded += quoted("suite") + ":" + quoted(entry.suite) + ","
            encoded += quoted("file") + ":" + quoted(entry.file) + ","
            encoded += quoted("status") + ":" + quoted(entry.status) + ","
            encoded += quoted("attempts") + ":[{" + quoted("status") + ":" + quoted(entry.status) + "}],"
            encoded += quoted("runner_metadata") + ":{" + quoted("runner") + ":" + quoted("swift_testing") + "}}"
            encodedCases.append(encoded)
        }

        // The key order is spelled out rather than left to a dictionary so the
        // same run always writes the same bytes.
        var report = "{"
        report += quoted("schema") + ":" + quoted("struo.test_results.v1") + ","
        report += quoted("target") + ":" + quoted(target) + ","
        report += quoted("runner") + ":{" + quoted("type") + ":" + quoted("swift_testing") + "," + quoted("metadata") + ":{}},"
        report += quoted("status") + ":" + quoted((exitCode == 0 && failed == 0) ? "passed" : "failed") + ","
        report += quoted("summary") + ":{"
        report += quoted("total") + ":" + String(encodedCases.count) + ","
        report += quoted("passed") + ":" + String(passed) + ","
        report += quoted("failed") + ":" + String(failed) + ","
        report += quoted("skipped") + ":" + String(skipped) + ","
        report += quoted("flaky") + ":0},"
        report += quoted("cases") + ":[" + encodedCases.joined(separator: ",") + "],"
        report += quoted("artifacts") + ":{"
        report += quoted("logs") + ":" + jsonArray(environmentPath("STRUO_TEST_LOG")) + ","
        report += quoted("native_results") + ":" + jsonArray(environmentPath("STRUO_TEST_NATIVE_RESULTS")) + "}}"
        try? report.write(toFile: resultsPath, atomically: true, encoding: .utf8)
    }
}

@main
@available(macOS 10.15, iOS 13, watchOS 6, tvOS 13, *)
@available(*, deprecated, message: "Not deprecated. Marked so that tests covering deprecated functionality do not warn.")
struct StruoTestEntryPoint {
    private static func requestedTestingLibrary() -> String {
        var arguments = CommandLine.arguments.makeIterator()
        while let argument = arguments.next() {
            if argument == "--testing-library", let name = arguments.next() {
                return name.lowercased()
            }
        }
        return "xctest"
    }

    static func main() async {
#if canImport(Testing)
        if Self.requestedTestingLibrary() == "swift-testing" {
            let exitCode: CInt = await Testing.__swiftPMEntryPoint()
            StruoTestReport.write(exitCode: exitCode)
            exit(exitCode)
        }
#endif
    }
}
"""

def _apple_swift_testing_helper(swiftc_path):
    # Running the testing library directly means loading the bundle and calling
    # its entry point, which a loadable bundle cannot do for itself. Every
    # Swift toolchain ships the small host that does it.
    path = _swift_toolchain_dir(swiftc_path) + "/usr/libexec/swift/pm/swiftpm-testing-helper"
    return path if host_file_exists(path) else ""

def _xcode_swift_bare_regex_end(source, start):
    if start > 0 and source[start - 1] not in b" \t\r\n([{=,:;" and source[start - 2:start] != b"*/":
        return 0
    if start + 1 == len(source) or source[start + 1] in b" \t\r\n/*":
        return 0
    slash, backslash = ord("/"), ord("\\")
    open_class, close_class = ord("["), ord("]")
    open_group, close_group = ord("("), ord(")")
    escaped = False
    classes = 0
    groups = 0
    trailing_space = False
    for index in range(start + 1, len(source)):
        ch = source[index]
        if ch in b"\r\n":
            return 0
        if escaped:
            escaped = False
            trailing_space = False
        elif ch == slash:
            return index + 1 if not classes and not groups and not trailing_space and (index + 1 == len(source) or source[index + 1] not in b"/*") else 0
        else:
            if ch == open_class:
                classes += 1
            elif ch == close_class and classes:
                classes -= 1
            elif not classes and ch == open_group:
                groups += 1
            elif not classes and ch == close_group:
                groups -= 1
                if groups < 0:
                    return 0
            escaped = ch == backslash
            trailing_space = ch in b" \t"
    return 0

def _xcode_swift_delimiter_suffix_matches(source, cursor, delimiter):
    if cursor + len(delimiter) > len(source):
        return False
    for offset in range(1, len(delimiter)):
        if source[cursor + offset] != delimiter[offset]:
            return False
    return True

def _xcode_swift_import_source(source, strip_inline_strings = False):
    if "/" not in source and '"""' not in source and (not strip_inline_strings or '"' not in source):
        return source
    # Swift's delimiters are ASCII. Byte offsets avoid rescanning the prefix
    # for every lookup, and retained spans still start and end at UTF-8 boundaries.
    source = bytes(source)
    length = len(source)
    newline, slash, star, quote, hash_sign, backslash = ord("\n"), ord("/"), ord("*"), ord('"'), ord("#"), ord("\\")
    open_group, close_group = ord("("), ord(")")
    parts = []
    start = 0
    cursor = 0
    block_depth = 0
    line_comment = False
    closing_quote = b""
    escape = b""
    hashes = 0
    interpolations = []
    for _ in range(length):
        if cursor >= length:
            break
        ch = source[cursor]
        if block_depth:
            if ch == newline:
                parts.append("\n")
            elif ch in b"/*" and cursor + 1 < length:
                following = source[cursor + 1]
                if ch == slash and following == star:
                    block_depth += 1
                    cursor += 2
                    continue
                if ch == star and following == slash:
                    block_depth -= 1
                    cursor += 2
                    if block_depth == 0 and not interpolations:
                        start = cursor
                    continue
        elif line_comment:
            if ch == newline:
                line_comment = False
                if interpolations:
                    parts.append("\n")
                else:
                    start = cursor
        elif closing_quote:
            if ch == closing_quote[0] and _xcode_swift_delimiter_suffix_matches(source, cursor, closing_quote):
                cursor += len(closing_quote)
                closing_quote = b""
                if not interpolations:
                    start = cursor
                continue
            if ch == backslash and _xcode_swift_delimiter_suffix_matches(source, cursor, escape):
                cursor += len(escape)
                if closing_quote[0] != slash and cursor < length and source[cursor] == open_group:
                    interpolations.append([closing_quote, escape, 1])
                    closing_quote = b""
                cursor += 1
                continue
            if ch == newline:
                parts.append("\n")
        elif ch == hash_sign:
            hashes += 1
        else:
            if ch == slash:
                if hashes:
                    if not interpolations:
                        parts.extend([str(source[start:cursor - hashes]), " "])
                    closing_quote = b"/" + b"#" * hashes
                    escape = b"\\"
                else:
                    following = source[cursor + 1] if cursor + 1 < length else 0
                    if following == slash:
                        if not interpolations:
                            parts.append(str(source[start:cursor]))
                        line_comment = True
                    elif following == star:
                        if not interpolations:
                            parts.extend([str(source[start:cursor]), " "])
                        block_depth = 1
                        cursor += 2
                        continue
                    else:
                        regex_end = _xcode_swift_bare_regex_end(source, cursor)
                        if regex_end:
                            if not interpolations:
                                parts.extend([str(source[start:cursor]), " "])
                                start = regex_end
                            cursor = regex_end
                            continue
            elif ch == quote:
                if not interpolations:
                    parts.extend([str(source[start:cursor - hashes]), " "])
                delimiter = b'"""' if source[cursor:cursor + 3] == b'"""' else b'"'
                closing_quote = delimiter + b"#" * hashes
                escape = b"\\" + b"#" * hashes
                cursor += len(delimiter)
                hashes = 0
                continue
            elif interpolations:
                if ch == open_group:
                    interpolations[-1][2] += 1
                elif ch == close_group:
                    interpolations[-1][2] -= 1
                    if interpolations[-1][2] == 0:
                        closing_quote, escape, _depth = interpolations.pop()
                elif ch == newline:
                    parts.append("\n")
            hashes = 0
        cursor += 1
    if not block_depth and not line_comment and not closing_quote and not interpolations:
        parts.append(str(source[start:]))
    return "".join(parts)

def _xcode_collect_swift_source_imports(contents, modules, public_only = False):
    modifiers = []
    pending = []
    for line in contents.split("\n"):
        words = pending + [word for word in line.strip().replace("\t", " ").split(" ") if word]
        pending = []
        if public_only and all([word in ["public", "package", "internal", "fileprivate", "private", "@_exported", "@_implementationOnly", "@preconcurrency", "@testable"] for word in words]):
            modifiers.extend(words)
            continue
        prefix = modifiers
        modifiers = []
        if "import" not in words:
            continue
        index = words.index("import")
        if public_only and [word for word in prefix + words[:index] if word != "@preconcurrency"] not in [[], ["public"], ["@_exported"]]:
            continue
        module_index = index + 1
        if module_index < len(words) and words[module_index] in ["typealias", "struct", "class", "enum", "protocol", "let", "var", "func"]:
            module_index += 1
        if module_index == len(words):
            pending = prefix + words
            continue
        if module_index < len(words):
            module = words[module_index].split(".")[0].strip("`")
            if module and module not in modules:
                modules.append(module)

def _apple_sources_import_xctest(sources):
    for source in sources:
        path = source if source.startswith("/") else workspace_root() + "/" + source
        if not host_file_exists(path):
            continue
        contents = host_file_read(path)
        if "import XCTest" in contents or "<XCTest/XCTest.h>" in contents:
            return True
        if source.endswith(".swift") and "XCTest" in contents:
            contents = contents.lstrip("\ufeff").replace("\r", "\n")
            imports = _xcode_swift_import_source(contents, strip_inline_strings = True)
            modules = []
            _xcode_collect_swift_source_imports(imports.replace(";", "\n").replace("\x0b", " ").replace("\x0c", " "), modules)
            if any([module.startswith("XCTest") for module in modules]):
                return True
    return False

def _apple_swift_testing_filter(selector):
    # Struo names a case `Suite/method`; the testing library matches a regular
    # expression against its own identifiers, which carry the module name in
    # front and the argument list behind.
    escaped = ""
    for index in range(len(selector)):
        character = selector[index]
        if character in ".^$*+?()[]{}|\\":
            escaped += "\\"
        escaped += character
    return escaped + "\\("

def _swift_testing_library_dir(swiftc_path, sdk_name):
    # Xcode publishes Swift Testing as a platform framework. A Swift toolchain
    # installed beside Xcode instead ships its own copy next to the compiler,
    # and its macro plugin expands to code only that copy declares. The two
    # move independently, so the compiler's own library wins when it has one.
    if _apple_xcode_facts() and not _apple_execution_toolchain():
        # The facts describe Xcode's default toolchain, which never has its own.
        return ""
    directory = _swift_toolchain_dir(swiftc_path) + "/usr/lib/swift/" + sdk_name + "/testing"
    if host_file_exists(directory + "/libTesting.dylib"):
        return directory
    return ""

def _unique_dirs(paths):
    seen = {}
    out = []
    for path in paths:
        directory = _parent_dir(path)
        if directory and directory not in seen:
            seen[directory] = True
            out.append(directory)
    return out

# --- Apple header map (.hmap) byte construction ---------------------
#
# Clang reads `.hmap` files via `-I <foo.hmap>`. The format is defined
# in LLVM's `clang/include/clang/Lex/HeaderMapTypes.h`. Layout (all
# little-endian on the platforms Struo targets):
#
#   offset  size   field
#   ------  ----   -----
#     0      4     magic         = 0x686D6170
#     4      2     version       = 1
#     6      2     reserved      = 0
#     8      4     strings_off
#    12      4     num_entries
#    16      4     num_buckets   (power of two)
#    20      4     max_value_len
#    24    12*N    buckets[N]    each { key_off, prefix_off, suffix_off }
#    ...     ?     string table  starts with a single 0 byte
#
# A bucket whose `key_off` is 0 is empty. Each `(key, value)` pair is
# stored with `value` in the bucket's `prefix_off` and an empty suffix;
# clang resolves a lookup by concatenating prefix + suffix, so an
# empty suffix means the value reads back verbatim. Keys hash
# case-insensitively (sum of lowercase byte * 13) and collisions are
# resolved by linear probing.

def _u32_le(value):
    return [
        value & 0xFF,
        (value >> 8) & 0xFF,
        (value >> 16) & 0xFF,
        (value >> 24) & 0xFF,
    ]

def _u16_le(value):
    return [
        value & 0xFF,
        (value >> 8) & 0xFF,
    ]

def _hmap_utf8(text):
    result = []
    for point in text.codepoints():
        if point < 0x80:
            result.append(point)
        elif point < 0x800:
            result.extend([0xc0 | (point >> 6), 0x80 | (point & 0x3f)])
        elif point < 0x10000:
            result.extend([0xe0 | (point >> 12), 0x80 | ((point >> 6) & 0x3f), 0x80 | (point & 0x3f)])
        else:
            result.extend([0xf0 | (point >> 18), 0x80 | ((point >> 12) & 0x3f), 0x80 | ((point >> 6) & 0x3f), 0x80 | (point & 0x3f)])
    return result

def _hmap_key(name):
    return "".join([ch.lower() if "A" <= ch and ch <= "Z" else ch for ch in name.elems()])

def _hmap_hash(key):
    result = 0
    for byte in _hmap_utf8(_hmap_key(key)):
        result = (result + byte * 13) & 0xFFFFFFFF
    return result

def _next_power_of_two(value):
    size = 1
    for _ in range(64):
        if size >= value:
            return size
        size = size * 2
    fail("hmap bucket count overflowed 2^64")

def _serialize_hmap(entries):
    # Build the string table. Offset 0 holds a single 0 byte so that
    # bucket slot 0 unambiguously means "empty".
    strings = [0]
    offset_for = {}

    def intern(string):
        if string in offset_for:
            return offset_for[string]
        offset = len(strings)
        bytes = _hmap_utf8(string)
        strings.extend(bytes)
        strings.append(0)
        offset_for[string] = (offset, len(bytes))
        return offset_for[string]

    entry_count = len(entries)
    raw_capacity = entry_count * 2
    if raw_capacity < 1:
        raw_capacity = 1
    num_buckets = _next_power_of_two(raw_capacity)

    buckets = []
    for _ in range(num_buckets):
        buckets.append((0, 0, 0))
    max_value_len = 0

    for key, value in entries.items():
        key_off, _ = intern(key)
        prefix_off, value_len = intern(value)
        suffix_off, _ = intern("")
        if value_len > max_value_len:
            max_value_len = value_len
        idx = _hmap_hash(key) & (num_buckets - 1)
        placed = False
        for _ in range(num_buckets):
            if buckets[idx][0] == 0:
                buckets[idx] = (key_off, prefix_off, suffix_off)
                placed = True
                break
            idx = (idx + 1) & (num_buckets - 1)
        if not placed:
            fail("hmap bucket array filled unexpectedly")

    HEADER_SIZE = 24
    BUCKET_SIZE = 12
    strings_off = HEADER_SIZE + num_buckets * BUCKET_SIZE

    out = []
    out.extend(_u32_le(0x686D6170))
    out.extend(_u16_le(1))
    out.extend(_u16_le(0))
    out.extend(_u32_le(strings_off))
    out.extend(_u32_le(entry_count))
    out.extend(_u32_le(num_buckets))
    out.extend(_u32_le(max_value_len))
    for bucket in buckets:
        out.extend(_u32_le(bucket[0]))
        out.extend(_u32_le(bucket[1]))
        out.extend(_u32_le(bucket[2]))
    out.extend(strings)
    return out

def _write_hmap(path, entries):
    write_path(path, _serialize_hmap(entries))

def _apple_project_quote_map(ctx, attrs, swift_only = False):
    headers = attrs.get("project_quote_headers") or []
    if not headers or (swift_only and attrs.get("project_quote_headers_clang_only")):
        return "", []
    path = declare_output("project-headers/project.hmap")
    # Resolve relative map values through the map's dedicated directory, not
    # a source directory that would also expose files not listed in the map.
    back_to_root = "../" * len(_parent_dir(path).split("/"))
    entries = {}
    seen = {}
    inputs = []
    for header in headers:
        header = _apple_external_input(ctx, header)
        inputs.append(header)
        name = _basename(header)
        key = _hmap_key(name)
        if key not in seen:
            seen[key] = True
            entries[name] = back_to_root + header
    _write_hmap(path, entries)
    companion_headers = _apple_header_inputs(ctx, attrs, _unique([_parent_dir(header) or "." for header in headers]))
    return path, _unique([path] + inputs + companion_headers)

def _apple_header_search_flags(directories, hmaps, swift = False, quote_map = ""):
    # Clang resolves relative hmap values through subsequent search directories.
    # Put maps before the first root without reordering authored directories.
    paths = directories
    if hmaps:
        paths = ["." if directory == "./" else directory for directory in directories]
        if "." not in paths:
            paths.append(".")
        root = paths.index(".")
        paths = paths[:root] + hmaps + paths[root:]
    flags = ["-iquote", quote_map, "-iquote", _parent_dir(quote_map)] if quote_map else []
    for path in paths:
        flags.extend(["-I", path])
    return [token for flag in flags for token in ["-Xcc", flag]] if swift else flags

# Normalise a dep reference written in `[target.attrs]` (`./AppCore`,
# `../web/Common`, or a root-relative `apps/ios/AppCore`) to the
# absolute target id Struo stores in `dep["label_id"]`. This keeps
# `exported_deps` membership checks correct even when the manifest
# author uses any of the three reference styles.
def _resolve_dep_ref(ref, package):
    if ref.startswith("./") or ref.startswith("../"):
        parts = package.split("/") if package else []
        for part in ref.split("/"):
            if part == "..":
                if parts:
                    parts.pop()
            elif part and part != ".":
                parts.append(part)
        return "/".join(parts)
    # Root-relative reference. Struo normalises top-level `deps` to this
    # shape; the same convention applies here.
    return ref

def _apple_framework_bundle(path, module_name, files, label_id, absorbed_static_archives = []):
    return {
        "path": path,
        "module_name": module_name,
        "files": files,
        "label_id": label_id,
        "absorbed_static_archives": absorbed_static_archives,
    }

def _apple_framework_binary_path(bundle):
    path = bundle.get("path") or ""
    module_name = bundle.get("module_name") or ""
    return bundle.get("binary") or (path + "/" + module_name if path and module_name else "")

def _apple_framework_compile_files(bundle):
    path = bundle.get("path") or ""
    binary = _apple_framework_binary_path(bundle)
    out = []
    for file in bundle.get("files") or []:
        is_interface = file == path + "/Headers" or "/Headers/" in file
        is_module_file = file.endswith(".modulemap") or file.endswith(".swiftmodule") or file.endswith(".swiftinterface") or file.endswith(".swiftdoc")
        if file == binary or is_interface or is_module_file:
            out.append(file)
    return _unique(out)

def _apple_framework_binary_inputs(deps):
    return {
        _apple_framework_binary_path(bundle): True
        for dep in deps
        for key in ["transitive_link_framework_bundles", "transitive_framework_bundles"]
        for bundle in dep.get(key) or []
        if bundle.get("path")
    }

def _apple_framework_link_stub(ctx, attrs, product_name, dylib, swiftc, linkopts):
    # Matches swift-build's intermediate `tapi stubify`: dependents link against
    # the framework's exported symbols, so an edit that keeps them relinks only
    # the framework itself. Its exclusions apply here too, and a script phase
    # may rewrite the binary the stub would describe.
    if _apple_execution_os() != "macos" or any([attrs.get(key) for key in ["_xcode_omit_link_stub", "prepackage_actions", "postbuild_actions"]]):
        return ""
    for flag in linkopts:
        if "-reexport" in flag or "mergeable" in flag or _apple_linker_response_arg(flag):
            return ""
    tapi = _parent_dir(swiftc["swiftc_path"]) + "/tapi"
    if not swiftc.get("toolchain") and not host_file_exists(tapi):
        return ""
    stub = declare_output("LinkStubs/" + product_name + ".framework/" + product_name + ".tbd")
    run_action(
        display_name = "Generate link stub · " + ctx["label"]["name"],
        argv = [tapi, "stubify", "-isysroot", swiftc["sdk_path"], dylib, "-o", stub],
        inputs = [dylib],
        outputs = [stub],
        depends_on_prior_actions = False,
        env = swiftc["env"], requires_toolchain = _apple_requires(swiftc),
        toolchain_identity = swiftc["identity"],
        identifier = "apple_framework_link_stub_" + product_name,
    )
    return stub

def _apple_framework_link_interfaces(deps, search_dirs, files):
    # Swap each framework that has a link stub for the stub, in the linker's
    # search path and in its inputs.
    stubs = {}
    stub_dirs = {}
    binary_dirs = {}
    for dep in deps:
        for key in ["transitive_link_framework_bundles", "transitive_framework_bundles"]:
            for bundle in dep.get(key) or []:
                parent = _parent_dir(bundle.get("path") or "")
                stub = bundle.get("link_stub")
                if stub:
                    stubs[_apple_framework_binary_path(bundle)] = stub
                    stub_dirs[parent] = _parent_dir(_parent_dir(stub))
                else:
                    binary_dirs[parent] = True
    dirs = []
    for directory in search_dirs:
        if directory in stub_dirs:
            dirs.append(stub_dirs[directory])
        if directory not in stub_dirs or directory in binary_dirs:
            dirs.append(directory)
    return (_unique(dirs), [stubs.get(file, file) for file in files])

def _apple_non_clang_framework_files(deps):
    # Only split bundles whose producer declares the dylib and interfaces
    # separately. Keep imported or opaque tree inputs as declared.
    non_clang_files = {}
    for dep in deps:
        for file in dep.get("non_clang_framework_files") or []:
            non_clang_files[file] = True
        for key in ["transitive_link_framework_bundles", "transitive_framework_bundles"]:
            for bundle in dep.get(key) or []:
                binary = bundle.get("binary")
                if not binary:
                    continue
                non_clang_files[binary] = True
                modules = bundle["path"] + "/Modules/"
                for file in bundle["files"]:
                    if file.startswith(modules) and (file.endswith(".swiftmodule") or file.endswith(".swiftinterface") or file.endswith(".swiftdoc")):
                        non_clang_files[file] = True
    return non_clang_files

def _apple_clang_framework_inputs(deps, files, extra_exclusions = []):
    non_clang_files = _apple_non_clang_framework_files(deps)
    for file in extra_exclusions:
        non_clang_files[file] = True
    return [file for file in files if file not in non_clang_files] if non_clang_files else files

def _apple_header_inputs(ctx, attrs, header_dirs):
    extensions = ["h", "hh", "hpp", "hxx", "inc", "inl", "ipp", "tpp", "def"]
    inputs = []
    for header_dir in header_dirs:
        if not header_dir or header_dir.startswith("/") or header_dir == ".struo" or header_dir.startswith(".struo/"):
            continue
        absolute_header_dir = workspace_root() + "/" + header_dir
        if not host_path_exists(absolute_header_dir):
            continue
        if header_dir == ".." or header_dir.startswith("../"):
            inputs.extend(_apple_external_headers(ctx, header_dir, extensions))
            continue
        if not host_path_is_within(absolute_header_dir, workspace_root()):
            snapshot = declare_output("external-header-inputs/tree/" + _apple_external_input_name(header_dir))
            materialize_host_tree(absolute_header_dir, snapshot, display_name = "Snapshot " + _basename(header_dir))
            inputs.append(snapshot)
            continue
        # Track link text separately from the headers at the destination. Walk
        # each real directory once even if many aliases lead to it.
        excluded = [".struo", ".git"]
        candidates = walk_workspace_files(header_dir, excluded_names = excluded)
        pending = [header_dir]
        seen = {header_dir: True}
        walk_limit = 4096
        for index in range(walk_limit):
            if index == len(pending):
                break
            directory = pending[index]
            for entry in walk_symlinks(directory, excluded_names = excluded, workspace_relative = True):
                link, target = entry.split("\x00", 1)
                absolute = workspace_root() + "/" + link
                if not host_directory_exists(absolute):
                    continue
                canonical = host_path_canonicalize(absolute)
                lexical = target if target.startswith("/") else absolute.rsplit("/", 1)[0] + "/" + target
                if _apple_normalize_absolute_path(lexical) != canonical:
                    # An intermediate link outside this search tree can change independently.
                    attrs["_untracked_header_links"] = True
                    continue
                resolved = _apple_workspace_relative(canonical)
                if resolved == workspace_root():
                    resolved = "."
                # Don't scan an arbitrary host tree or assume the compiler
                # won't use it. Compile again even when the link text is stable.
                if resolved.startswith("/") or any([part in excluded for part in resolved.split("/")]):
                    attrs["_untracked_header_links"] = True
                    continue
                inputs.append(link)
                if resolved not in seen and header_dir != "." and not resolved.startswith(header_dir + "/"):
                    if len(pending) == walk_limit:
                        fail("Too many linked directories in header search path: " + header_dir)
                    seen[resolved] = True
                    pending.append(resolved)
                    candidates.extend(walk_workspace_files(resolved, excluded_names = excluded))
        for candidate in candidates:
            is_header = False
            for extension in extensions:
                if candidate.endswith("." + extension):
                    is_header = True
                    break
            if not is_header:
                continue
            absolute_candidate = workspace_root() + "/" + candidate
            if host_path_is_within(absolute_candidate, workspace_root()):
                inputs.append(candidate)
            elif host_file_exists(absolute_candidate):
                snapshot = declare_output("external-header-inputs/file/" + _apple_external_input_name(candidate))
                materialize_host_file(absolute_candidate, snapshot, display_name = "Snapshot " + _basename(candidate))
                inputs.append(snapshot)
    return _unique(inputs)

def _apple_private_header_inputs(ctx, attrs, header_dirs):
    input_dirs = attrs.get("_xcode_header_input_dirs")
    if input_dirs:
        header_dirs = _unique(header_dirs + [_package_relative(ctx, path) for path in input_dirs])
    explicit = [_apple_external_input(ctx, header) for header in attrs.get("private_headers") or []]
    return _unique(explicit + _apple_header_inputs(ctx, attrs, header_dirs)), explicit

def _apple_external_headers(ctx, header_dir, extensions):
    # Snapshot only the headers under a search directory outside the
    # workspace. The workspace may sit inside that directory; its own files
    # are already reachable as workspace inputs.
    absolute_dir = workspace_root() + "/" + header_dir
    argv = [host_which("find"), absolute_dir, "-type", "f", "("]
    for index, extension in enumerate(extensions):
        argv.extend((["-o"] if index else []) + ["-name", "*." + extension])
    argv.append(")")
    root = workspace_root() + "/"
    out = []
    for found in host_command(argv).split("\n"):
        if not found or not found.startswith(absolute_dir + "/") or "/.struo/" in found:
            continue
        relative = header_dir + found[len(absolute_dir):]
        if _apple_normalize_absolute_path(root + relative).startswith(root):
            continue
        out.append(_apple_external_input(ctx, relative))
    return out

def _apple_compile_header_dir(ctx, header_dir):
    # Compilers read headers outside the workspace from their snapshots.
    if header_dir == ".." or header_dir.startswith("../"):
        return ctx["build_dir"] + "/external-inputs/" + _apple_external_input_name(header_dir)
    return header_dir

def _apple_legacy_framework_bundles(dep, include_transitive):
    direct_path = dep.get("framework_path") or ""
    paths = dep.get("transitive_frameworks") if include_transitive else None
    if paths == None:
        paths = [direct_path] if direct_path else []
    out = []
    for path in paths:
        module_name = ""
        files = []
        absorbed_static_archives = []
        if path == direct_path:
            module_name = dep.get("framework_module_name") or ""
            files = dep.get("framework_files") or []
            absorbed_static_archives = dep.get("absorbed_static_archives") or []
        out.append(_apple_framework_bundle(
            path,
            module_name,
            files,
            dep.get("label_id") or "",
            absorbed_static_archives,
        ))
    return out

def _apple_dep_framework_bundles(dep, key, include_transitive):
    bundles = dep.get(key)
    if bundles != None:
        return bundles
    return _apple_legacy_framework_bundles(dep, include_transitive)

def _apple_collect_framework_bundles(deps, key, own_bundles, include_transitive):
    seen = {}
    out = []
    for bundle in own_bundles:
        path = bundle.get("path") or ""
        if path and path not in seen:
            seen[path] = True
            out.append(bundle)
    for dep in deps:
        for bundle in _apple_dep_framework_bundles(dep, key, include_transitive):
            path = bundle.get("path") or ""
            if path and path not in seen:
                seen[path] = True
                out.append(bundle)
    return out

def _apple_collect_link_framework_bundles(deps, own_bundles = []):
    return _apple_collect_framework_bundles(deps, "transitive_link_framework_bundles", own_bundles, False)

def _apple_collect_runtime_framework_bundles(deps, own_bundles = []):
    return _apple_collect_framework_bundles(deps, "transitive_framework_bundles", own_bundles, True)

def _apple_test_framework_layout(ctx, deps, hosted):
    bundles = _apple_collect_runtime_framework_bundles(deps)
    authored_refs = ctx["attr"].get("_xcode_test_framework_embeds")
    if hosted or authored_refs == None:
        return (bundles, [])
    authored = {_package_relative(ctx, ref[2:]): True for ref in authored_refs}
    by_name = {}
    for bundle in bundles:
        by_name.setdefault(_basename(bundle["path"]), []).append(bundle)
    embedded = []
    external = []
    for copies in by_name.values():
        if len(copies) != 2 or copies[0].get("xcframework") == copies[1].get("xcframework"):
            embedded.extend(copies)
            continue
        # A linked XCFramework slice and a built framework can coexist in
        # separate Xcode product directories without either being a copy input.
        explicit = [bundle for bundle in copies if bundle.get("label_id") in authored]
        if explicit:
            embedded.extend(explicit)
        else:
            external.extend(copies)
    return (embedded, external)

def _apple_disable_static_framework_autolinking(argv, framework_bundles, deps):
    inferred = {dep["label_id"]: dep["_xcode_inferred_archives"] for dep in deps if dep.get("_xcode_inferred_archives")}
    explicit = {path: True for dep in deps for path in _transitive_list(dep.get("transitive_archives"))} if inferred else {}
    for bundle in framework_bundles:
        module_name = bundle.get("module_name") or ""
        inferred_archives = inferred.get(bundle.get("label_id")) or []
        if inferred_archives and not any([archive in explicit for archive in inferred_archives]):
            continue
        if bundle.get("linkage") == "static" and module_name:
            argv.extend(["-Xfrontend", "-disable-autolink-framework", "-Xfrontend", module_name])

def _apple_resource_bundle(path, files, label_id, signature):
    return {
        "path": path,
        "files": files,
        "label_id": label_id,
        "signature": signature,
    }

def _apple_collect_resource_bundles(deps, own_bundles = []):
    seen = {}
    out = []
    for bundle in own_bundles:
        path = bundle.get("path") or ""
        if path and path not in seen:
            seen[path] = True
            out.append(bundle)
    for dep in deps:
        for bundle in dep.get("transitive_resource_bundles") or []:
            path = bundle.get("path") or ""
            if path and path not in seen:
                seen[path] = True
                out.append(bundle)
    return out

def _apple_stage_framework_headers(headers, framework_root, compile_framework_root, module_name):
    if not headers:
        return []
    framework_headers = framework_root + "/Headers"
    compile_framework_headers = compile_framework_root + "/Headers"
    staged_headers = []
    for header in headers:
        header_name = _basename(header)
        framework_header = framework_headers + "/" + header_name
        compile_framework_header = compile_framework_headers + "/" + header_name
        copy_path(
            header,
            framework_header,
            inputs = [header],
            identifier = "stage_framework_header_" + module_name + "_" + header_name,
            source_files = _action_source_files([header]),
        )
        copy_path(
            header,
            compile_framework_header,
            inputs = [header],
            identifier = "stage_unextended_framework_header_" + module_name + "_" + header_name,
            source_files = _action_source_files([header]),
        )
        staged_headers.append(framework_header)
        staged_headers.append(compile_framework_header)
    return staged_headers

def _apple_framework_bundle_paths(bundles):
    return [bundle["path"] for bundle in bundles]

def _apple_collect_alwayslink_archives(deps):
    archives = []
    for dep in deps:
        for archive in dep.get("transitive_alwayslink_archives") or []:
            if archive and archive not in archives:
                archives.append(archive)
    return archives

def _apple_append_archives(argv, archives, alwayslink_archives, linker_only = False):
    for archive in archives:
        if archive in alwayslink_archives:
            argv.extend(["-Xlinker", "-force_load", "-Xlinker", archive])
        elif linker_only:
            argv.extend(["-Xlinker", archive])
        else:
            argv.append(archive)

def _apple_append_weak_framework(argv, framework):
    argv.extend(["-Xlinker", "-weak_framework", "-Xlinker", framework])

_APPLE_LINK_OPTION_ARITY = {
    "-F": 1,
    "-Fsystem": 1,
    "-L": 1,
    "-Xcc": 1,
    "-Xclang": 1,
    "-framework": 1,
    "-l": 1,
    "-weak_framework": 1,
}

_APPLE_FORWARDED_LINK_OPTION_ARITY = {
    "-L": 1,
    "-alias": 2,
    "-bundle_loader": 1,
    "-compatibility_version": 1,
    "-current_version": 1,
    "-e": 1,
    "-exported_symbols_list": 1,
    "-filelist": 1,
    "-force_load": 1,
    "-framework": 1,
    "-install_name": 1,
    "-order_file": 1,
    "-rpath": 1,
    "-sectcreate": 3,
    "-segprot": 3,
    "-u": 1,
    "-undefined": 1,
    "-unexported_symbols_list": 1,
    "-weak_framework": 1,
}

def _apple_unique_linkopts(values):
    return _unique_args(
        values,
        option_arity = _APPLE_LINK_OPTION_ARITY,
        forwarder = "-Xlinker",
        forwarded_option_arity = _APPLE_FORWARDED_LINK_OPTION_ARITY,
    )

def _apple_default_runpath_flags(path, linkopts):
    flags = ["-Xlinker", "-rpath", "-Xlinker", path]
    for index, option in enumerate(linkopts):
        if option == "-rpath" and index > 0 and linkopts[index - 1:index + 3] == flags:
            return []
    return flags

def _apple_collect_transitive_linkopts(deps, own_values):
    values = list(own_values)
    for dep in deps:
        values.extend(dep.get("transitive_linkopts") or [])
    return _apple_unique_linkopts(values)

def _apple_application_driver_linkopts(options, clang):
    expanded = []
    skip = 0
    for option in options:
        if skip:
            expanded.append(option)
            skip -= 1
        elif not clang and option.startswith("-Wl,"):
            for argument in option[4:].split(","):
                expanded.extend(["-Xlinker", argument])
        else:
            expanded.append("-fprofile-instr-generate" if clang and option == "-profile-generate" else option)
            skip = 1 if option == "-Xlinker" else _APPLE_LINK_OPTION_ARITY.get(option, 0)
    return expanded

def _apple_mixed_framework_linkopts(options, search_dirs, archives, inputs):
    if not search_dirs or not archives or _apple_execution_os() != "macos":
        return options
    # Clang can put forwarded -F options ahead of the driver's search paths.
    # Only rewrite complete option groups that cannot redirect a name lookup.
    directory = search_dirs[0]
    if directory.startswith("/") or directory.startswith("@") or ".." in directory.split("/"):
        return options
    out = []
    end = 0
    all_load = False
    for index in range(len(options)):
        if index < end:
            continue
        option = options[index]
        if option == "-framework" and index + 1 < len(options):
            end = index + 2
        elif options[index:index + 3] == ["-Xlinker", "-framework", "-Xlinker"] and index + 3 < len(options):
            end = index + 4
        elif option == "-L" and index + 1 < len(options) and not options[index + 1].startswith("-"):
            end = index + 2
            out.extend(options[index:end])
            continue
        elif option.startswith("-L") and option != "-L":
            out.append(option)
            continue
        elif option == "-Xlinker" and index + 1 < len(options) and options[index + 1] in ["-all_load", "-dead_strip"]:
            end = index + 2
            all_load = all_load or options[index + 1] == "-all_load"
            out.extend(options[index:end])
            continue
        else:
            return options
        name = options[end - 1]
        if not name or name.startswith("-") or name.startswith("@") or "/" in name or "," in name or "." in name:
            return options
        binary = directory + "/" + name + ".framework/" + name
        stub = binary + ".tbd"
        if binary in archives and stub not in inputs and not host_path_exists(workspace_root() + "/" + stub):
            continue
        out.extend(options[index:end])
    return out if all_load else options

def _apple_swift_eager_link_framework_names(options, swift_flags):
    load_flags = ["-all_load", "-ObjC"]
    if not any([flag in options for flag in load_flags]):
        return []
    # Forwarded options and authored search paths can change the lookup.
    for flag in swift_flags:
        if flag.startswith(("-F", "-Wl,")) or flag.split("=", 1)[0] in ["-Xlinker", "-Xclang-linker", "-Xlinker-driver", "-working-directory"]:
            return []
    names = []
    end = 0
    eager_load = False
    for index in range(len(options)):
        if index < end:
            continue
        option = options[index]
        if option in ["-framework", "-L", "-l", "-weak_framework"] and index + 1 < len(options):
            end = index + 2
        elif option.startswith(("-L", "-l")) and option not in ["-L", "-l"] and not option.startswith(("-ld-path", "-link-objc-runtime", "-load", "-lazy", "-lto")):
            continue
        elif option == "-Xlinker" and index + 1 < len(options):
            option = options[index + 1]
            arity = _APPLE_FORWARDED_LINK_OPTION_ARITY.get(option)
            if arity == None and option not in load_flags and option != "-dead_strip":
                return []
            end = index + 2
            for _ in range(arity or 0):
                if end + 1 >= len(options) or options[end] != "-Xlinker":
                    return []
                end += 2
            eager_load = eager_load or option in load_flags
        else:
            return []
        if option == "-framework":
            name = options[end - 1]
            if not name or name.startswith(("-", "@")) or "/" in name or "," in name or "." in name:
                return []
            names.append(name)
    return names if eager_load else []

def _apple_named_static_framework_archive(name, search_dirs, archives, inputs):
    root = workspace_root() + "/"
    for directory in search_dirs:
        # A toolchain placeholder has no analysis-time path to check for shadows.
        if _apple_is_toolchain_text(directory) or directory.startswith("@") or ".." in directory.split("/"):
            return ""
        bundle = directory + "/" + name + ".framework"
        binary = bundle + "/" + name
        stub = binary + ".tbd"
        absolute_bundle = bundle if bundle.startswith("/") else root + bundle
        if binary in archives:
            return binary if stub not in inputs and not host_path_exists(absolute_bundle + "/" + name + ".tbd") else ""
        if binary in inputs or stub in inputs or bundle in inputs or host_path_exists(absolute_bundle):
            return ""
    return ""

def _apple_append_swift_framework_archives(argv, options, swift_flags, archives, alwayslink_archives, framework_inputs):
    if archives and _apple_execution_os() == "macos":
        names = _apple_swift_eager_link_framework_names(options, swift_flags)
        if names:
            # Read the assembled command: the large split puts dependency
            # paths before Testing, unlike the small split and combined link.
            search_dirs = []
            end = 1
            for index in range(1, len(argv) - 1):
                if index < end:
                    continue
                flag = argv[index]
                if flag == "-F":
                    search_dirs.append(argv[index + 1])
                end = index + (3 if flag == "-scanner-prefix-map-paths" else 2 if flag in _APPLE_SWIFT_DRIVER_ONE_OPERAND else 1)
            redundant = {}
            for name in names:
                archive = _apple_named_static_framework_archive(name, search_dirs, archives, framework_inputs)
                if archive and archive not in alwayslink_archives:
                    redundant[archive] = True
            if redundant:
                archives = [archive for archive in archives if archive not in redundant]
    _apple_append_archives(argv, archives, alwayslink_archives, linker_only = True)

def _validate_apple_native_deps(deps, consumer_label):
    for dep in deps:
        if dep.get("target_kind") != "rust_library":
            continue
        crate_type = dep.get("crate_type") or ""
        if crate_type == "staticlib":
            continue
        label = dep.get("label_id") or "dependency"
        fail(consumer_label + ": Rust library dep `" + label + "` has crate_type `" + crate_type + "` and does not provide an Apple static library; set crate_type = \"staticlib\" for Apple consumers")

def _apple_binary_swift_plugin_dep(ctx):
    descriptors = []
    index = 0
    for descriptor in ctx["attr"].get("binary_swift_plugins") or []:
        separator = descriptor.find("#")
        if separator <= 0 or separator == len(descriptor) - 1:
            fail(ctx["label"]["id"] + ": binary Swift plugin `" + descriptor + "` must use the `<executable>#<module>` form")
        source = descriptor[:separator]
        module_name = descriptor[separator + 1:]
        executable = ""
        if source.startswith("/"):
            if not host_file_exists(source):
                fail(ctx["label"]["id"] + ": binary Swift plugin executable does not exist: " + source)
            source_dir = _parent_dir(source)
            if not source_dir or source_dir == "/":
                fail(ctx["label"]["id"] + ": binary Swift plugin executable must be inside a host directory: " + source)
            snapshot = declare_output("binary-swift-plugins/" + str(index))
            materialize_host_tree(source_dir, snapshot)
            executable = snapshot + "/" + _basename(source)
        else:
            executable = _package_relative(ctx, source)
        descriptors.append(executable + "#" + module_name)
        index += 1
    if not descriptors:
        return None
    return {
        "label_id": ctx["label"]["id"] + "#binary-swift-plugins",
        "transitive_plugin_executables": descriptors,
    }

def _apple_xcode_xcframework_search_dep(ctx, deps):
    searches = ctx["attr"].get("_xcode_xcframework_search_inputs") or {}
    if not searches:
        return None
    frameworks = {bundle["path"]: bundle["files"] for bundle in _apple_collect_link_framework_bundles(deps)}
    inputs = []
    for path, framework in searches.items():
        if framework in frameworks:
            # Normal framework compile inputs omit private header directories.
            inputs.extend([file for file in frameworks[framework] if file == path or file.startswith(path + "/")])
        else:
            inputs.extend(_apple_xcframework_files(path))
    return {
        "label_id": ctx["label"]["id"] + "#xcframework-search-paths",
        "transitive_framework_files": _unique(inputs),
    }

def _apple_xcode_modulemap_products(ctx):
    return (ctx.get("deps_by_role") or {}).get("modulemap_products") or []

def _apple_xcode_compiler_flags(ctx, attrs, key):
    flags = attrs.get(key) or []
    maps = (attrs.get("_xcode_product_modulemaps") or {}).get(key)
    if not flags or not maps:
        return flags
    products = {dep["label_id"]: dep["_xcode_clang_interface"]["modulemap"] for dep in _apple_xcode_modulemap_products(ctx) if dep.get("_xcode_clang_interface")}
    resolved = None
    for index, ref in maps.items():
        path = products.get(_resolve_dep_ref(ref, ctx["label"]["package"]))
        if path:
            if resolved == None:
                resolved = list(flags)
            resolved[int(index)] = "-fmodule-map-file=" + path
    return resolved if resolved != None else flags

def _apple_xcode_framework_clang_interface(path, modulemap, files):
    if not modulemap:
        return None
    headers = path + "/Headers"
    return {
        "modulemap": modulemap,
        "files": [modulemap] + [file for file in files if file == headers or file.startswith(headers + "/")],
        "search_dirs": [_parent_dir(path)],
        "overlays": [],
    }

def _apple_native_deps(ctx, deps = None):
    out = []
    materialized = {}
    inferred_refs = ctx["attr"].get("_xcode_inferred_xcframeworks")
    inferred = {_resolve_dep_ref(ref, ctx["label"]["package"]): True for ref in inferred_refs} if inferred_refs else None
    for dep in ctx["deps"] if deps == None else deps:
        provider = _apple_materialize_native_dep(ctx, dep, materialized)
        if inferred and provider.get("label_id") in inferred:
            archives = provider.get("transitive_archives")
            if archives:
                # Xcode discovers the module here, not a positional link input.
                # Keep raw archives searchable for module-map `link` directives.
                search = ["-L" + _parent_dir(path) for path in archives if path.endswith(".a")]
                provider = dict(provider, transitive_archives = [], _xcode_inferred_archives = archives)
                if search:
                    provider["transitive_linkopts"] = _apple_unique_linkopts((provider.get("transitive_linkopts") or []) + search)
        out.append(provider)
    xcframework_search_dep = _apple_xcode_xcframework_search_dep(ctx, out)
    if xcframework_search_dep != None:
        out.append(xcframework_search_dep)
    clang_interfaces = [dep["_xcode_clang_interface"] for dep in _apple_xcode_modulemap_products(ctx) if dep.get("_xcode_clang_interface")]
    if clang_interfaces:
        out.append({
            "label_id": ctx["label"]["id"] + "#product-modulemaps",
            "transitive_framework_files": _unique([file for interface in clang_interfaces for file in interface["files"]]),
            "transitive_framework_search_dirs": _unique([dir for interface in clang_interfaces for dir in interface["search_dirs"]]),
            "transitive_vfs_overlays": _unique([overlay for interface in clang_interfaces for overlay in interface["overlays"]]),
        })
    for tool in (ctx.get("deps_by_role") or {}).get("build_tools") or []:
        out.append({
            "label_id": tool["label_id"],
            "transitive_plugin_dylibs": tool.get("transitive_plugin_dylibs") or [],
            "transitive_plugin_executables": tool.get("transitive_plugin_executables") or [],
            "transitive_plugin_resource_inputs": tool.get("transitive_plugin_resource_inputs") or [],
        })
    binary_swift_plugins = _apple_binary_swift_plugin_dep(ctx)
    if binary_swift_plugins != None:
        out.append(binary_swift_plugins)
    return out

# A select-shape attribute value is a dict with exactly one `select`
# key whose value is itself a dict from configuration tokens to
# branches:
#
#   defines = { select = { ios = ["FOO"], default = [] } }
#
# `_is_select_shape` detects that shape so the resolver can fan out
# without conflating it with regular `dict` attribute values.

def _is_select_shape(value):
    if type(value) != "dict":
        return False
    if len(value) != 1:
        return False
    inner = value.get("select")
    if inner == None:
        return False
    return type(inner) == "dict"

# Active configuration tokens for an Apple target. Selects match
# against these tokens: `platform` ("ios", "macos", ...), `sdk_variant`
# ("simulator", "device"), each entry of `archs` ("arm64", "x86_64",
# ...), and the literal token `mac_catalyst` when the attribute is on.
#
# The four input attributes themselves cannot be selects (there is no
# way to resolve a select on `platform` because the resolver needs
# `platform` to decide). `_apple_config_tokens` fails loudly if any of
# them is a select-shape dict instead of resolving to a misleading
# empty token list.

def _apple_config_tokens(ctx, attrs, label_id):
    for input_key in ["platform", "sdk_variant", "archs", "mac_catalyst"]:
        if _is_select_shape(attrs.get(input_key)):
            fail(label_id + ": attribute `" + input_key + "` cannot use select() because the configuration depends on it")

    tokens = []
    platform = attrs.get("platform")
    if platform and type(platform) == "string":
        tokens.append(platform)
    sdk_variant = attrs.get("sdk_variant")
    if sdk_variant and type(sdk_variant) == "string":
        tokens.append(sdk_variant)
    archs = attrs.get("archs")
    if archs == None or (type(archs) == "list" and len(archs) == 0):
        archs = [_apple_default_arch(platform, sdk_variant or "simulator")]
    if type(archs) == "list":
        for arch in archs:
            if type(arch) == "string" and arch not in tokens:
                tokens.append(arch)
    if attrs.get("mac_catalyst"):
        tokens.append("mac_catalyst")
    return _configuration_tokens(ctx, tokens)

def _select_branch_for_tokens(branches, tokens, label_id, attr_name):
    matching = []
    for key in branches.keys():
        if key == "default":
            continue
        match = True
        for part in key.split(":"):
            if part not in tokens:
                match = False
                break
        if match:
            matching.append(key)
    if len(matching) == 0:
        if "default" in branches:
            return "default"
        fail(label_id + ": select() on `" + attr_name + "` has no branch matching the configuration and no `default` (branches: " + str(branches.keys()) + ")")
    if len(matching) == 1:
        return matching[0]
    # Prefer the most specific (longest) key when several match. This
    # lets `ios:simulator` beat a bare `ios` branch when both are
    # eligible.
    longest = matching[0]
    for key in matching:
        if len(key) > len(longest):
            longest = key
    return longest

def _resolve_select(value, tokens, label_id, attr_name):
    if _is_concat_value(value):
        return _concat_resolved([_resolve_select(part, tokens, label_id, attr_name) for part in value["concat"]], label_id, attr_name)
    if _is_select_shape(value):
        branches = value["select"]
        key = _select_branch_for_tokens(branches, tokens, label_id, attr_name)
        return _resolve_select(branches[key], tokens, label_id, attr_name)
    if type(value) == "list":
        return [_resolve_select(item, tokens, label_id, attr_name) for item in value]
    if type(value) == "dict":
        return {k: _resolve_select(v, tokens, label_id, attr_name) for k, v in value.items()}
    return value

def _resolve_attrs(ctx, attrs, label_id, non_configurable):
    tokens = _apple_config_tokens(ctx, attrs, label_id)
    out = {}
    for key, value in attrs.items():
        if key in non_configurable and _is_select_shape(value):
            fail(label_id + ": attribute `" + key + "` is not configurable but uses select()")
        out[key] = _resolve_select(value, tokens, label_id, key)
    if _apple_execution_toolchain() and out.get("explicit_modules"):
        fail(label_id + ": explicit_modules is not yet supported with an image-bound execution toolchain; set explicit_modules = false")
    if _apple_execution_os() == "linux":
        if out.get("mac_catalyst"):
            fail(label_id + ": Mac Catalyst is not supported by the Linux Darwin SDK; set mac_catalyst = false")
        if out.get("swift_testing") or out.get("xctest_support"):
            fail(label_id + ": Apple testing frameworks require macOS; set swift_testing = false and xctest_support = false for Linux builds")
    return _apple_build_tool_attrs(ctx, out)

def _attr_has_value(value):
    if value == None:
        return False
    if type(value) == "string" and value == "":
        return False
    if type(value) == "list" and len(value) == 0:
        return False
    if type(value) == "dict" and len(value) == 0:
        return False
    return True

def _reject_unsupported_attrs(attrs, label_id, keys):
    for key in keys:
        if key in attrs and _attr_has_value(attrs.get(key)):
            fail(label_id + ": attribute `" + key + "` is declared but not implemented by this target kind yet")

def _select_mentions_any(branches, tokens):
    for key in branches.keys():
        for part in key.split(":"):
            if part in tokens:
                return True
    return False

def _reject_multi_arch_selects(attrs, label_id, archs):
    if len(archs) <= 1:
        return
    arch_tokens = {}
    for arch in archs:
        arch_tokens[arch] = True
    for key, value in attrs.items():
        if _is_select_shape(value) and _select_mentions_any(value["select"], arch_tokens):
            fail(label_id + ": attribute `" + key + "` cannot select on architecture when `archs` contains multiple values")

def _shell_literal(value):
    return "'" + value.replace("'", "'\"'\"'") + "'"

def _shell_words(values):
    out = []
    for value in values:
        out.append(_shell_literal(value))
    return " ".join(out)

def _json_escape(value):
    return value.replace("\\", "\\\\").replace("\"", "\\\"").replace("\n", "\\n").replace("\r", "\\r").replace("\t", "\\t")

def _json_literal(value):
    return "\"" + _json_escape(value) + "\""

# Each run uses a simulator Struo owns, named after its device type and
# runtime, created on first use and reused afterwards, the model rules_apple's
# simulator creator uses. Without an explicit OS version, the runtime matches
# the SDK the bundle was built with, falling back to the newest installed
# runtime of the platform.
_APPLE_SIMULATORS = {
    "ios": ("iOS", "iphonesimulator", "iPhone 15"),
    "tvos": ("tvOS", "appletvsimulator", "Apple TV 4K (3rd generation)"),
    "watchos": ("watchOS", "watchsimulator", "Apple Watch Series 9 (45mm)"),
    "visionos": ("visionOS", "xrsimulator", "Apple Vision Pro"),
    "xros": ("visionOS", "xrsimulator", "Apple Vision Pro"),
}

# Actions that may create a Struo simulator hold this slot, so parallel test
# batches and launches cannot each create the same missing simulator.
_APPLE_SIMULATOR_CREATION_SLOT = "apple-simulator-create"

def _apple_simulator_selection_script(xcrun, platform, device_type = "", os_version = ""):
    os_name, sdk, default_device_type = _APPLE_SIMULATORS[platform]
    device_type = device_type or default_device_type
    if os_version:
        version_lookup = "version=" + _shell_literal(os_version) + "\n  fallback=''"
        missing_runtime = "no " + os_name + " " + os_version + " simulator runtime is installed; install it with: xcodebuild -downloadPlatform " + os_name + " -buildVersion " + os_version + ", or list installed runtimes with: xcrun simctl list runtimes"
    else:
        version_lookup = "version=$(" + _shell_literal(xcrun) + " --sdk " + sdk + " --show-sdk-version 2>/dev/null || true)\n  fallback=1"
        missing_runtime = "no " + os_name + " simulator runtime is installed; install one with: xcodebuild -downloadPlatform " + os_name
    return """simulator_id="${{STRUO_APPLE_SIMULATOR_UDID:-${{simulator_id:-}}}}"
if [ -z "$simulator_id" ]; then
  {version_lookup}
  runtime=$({xcrun} simctl list runtimes available | sed -n {runtime_filter} | awk -v version="$version" -v fallback="$fallback" '$1 == version || index($1, version ".") == 1 {{ match_line = $0 }} {{ last = $0 }} END {{ print (match_line != "" ? match_line : (fallback != "" ? last : "")) }}')
  if [ -z "$runtime" ]; then
    echo {missing_runtime} >&2
    exit 1
  fi
  simulator_name={simulator_name_prefix}"${{runtime%% *}})"
  simulator_id=$({xcrun} simctl list devices available | awk -v prefix="    $simulator_name (" 'index($0, prefix) == 1 {{ rest = substr($0, length(prefix) + 1); print substr(rest, 1, index(rest, ")") - 1); exit }}')
  if [ -z "$simulator_id" ]; then
    simulator_id=$({xcrun} simctl create "$simulator_name" {device_type_literal} "${{runtime#* }}") || {{
      echo "error: could not create the $simulator_name simulator; check device_type against: xcrun simctl list devicetypes" >&2
      exit 1
    }}
  fi
fi
""".format(
        xcrun = _shell_literal(xcrun),
        version_lookup = version_lookup,
        missing_runtime = _shell_literal("error: " + missing_runtime),
        simulator_name_prefix = _shell_literal("Struo " + device_type + " (" + os_name + " "),
        device_type_literal = _shell_literal(device_type),
        runtime_filter = _shell_literal("s/^" + os_name + " \\([0-9.][0-9.]*\\) (.*) - \\(com\\.apple\\.CoreSimulator\\.SimRuntime\\.[^ ]*\\)[[:space:]]*$/\\1 \\2/p"),
    )

_APPLE_SIMULATOR_FAMILIES = {
    "ios": "iPhone,iPad",
    "tvos": "Apple TV",
    "watchos": "Apple Watch",
    "visionos": "Apple Vision",
    "xros": "Apple Vision",
}

# Ranks the simulators that `simctl list devicetypes` and `simctl list devices
# available` print: the runtime must be at least `min` (and match `want_os`
# when set), the device name must start with one of the platform's families
# (and equal `want_type` when set). Booted beats shut down, an earlier family
# beats a later one, and a newer device type beats an older one.
_APPLE_SIMULATOR_RANKING = """
function version(s,  parts, count) {
  count = split(s, parts, ".")
  return parts[1] * 65536 + (count > 1 ? parts[2] : 0) * 256 + (count > 2 ? parts[3] : 0)
}
BEGIN { family_count = split(families, family, ",") }
/^== Devices ==/ { devices = 1; next }
!devices {
  if (match($0, / \(com\.apple\.CoreSimulator\.SimDeviceType\.[^)]*\)[[:space:]]*$/)) type_rank[substr($0, 1, RSTART - 1)] = NR
  next
}
/^-- / {
  runtime_ok = $2 == os && version($3) >= version(min) && (want_os == "" || $3 == want_os || index($3, want_os ".") == 1)
  next
}
runtime_ok && match($0, / \([0-9A-Fa-f-]+\) \((Booted|Shutdown)\)[[:space:]]*$/) {
  name = substr($0, 5, RSTART - 5)
  rest = substr($0, RSTART + 2)
  udid = substr(rest, 1, index(rest, ")") - 1)
  if (want_type != "" && tolower(name) != tolower(want_type)) next
  family_rank = 0
  for (i = 1; i <= family_count; i++) if (!family_rank && index(name, family[i]) == 1) family_rank = family_count - i + 1
  if (!family_rank) next
  score = (index(rest, "(Booted)") ? 2 : 1) * 100000000 + family_rank * 1000000 + type_rank[name]
  if (score > best) { best = score; best_udid = udid }
}
END { print best_udid }
"""

# `struo run` follows rules_apple's `bazel run`: it uses the best compatible
# simulator that already exists and creates one only when none fits.
def _apple_simulator_run_selection_script(xcrun, platform, minimum_os, device_type = "", os_version = ""):
    os_name = _APPLE_SIMULATORS[platform][0]
    return """simulator_id=""
if [ -z "${{STRUO_APPLE_SIMULATOR_UDID:-}}" ]; then
  simulator_id=$({{ {xcrun} simctl list devicetypes; {xcrun} simctl list devices available; }} | awk -v os={os_name} -v min={minimum_os} -v want_os={os_version} -v want_type={device_type} -v families={families} {ranking})
fi
""".format(
        xcrun = _shell_literal(xcrun),
        os_name = _shell_literal(os_name),
        minimum_os = _shell_literal(minimum_os),
        os_version = _shell_literal(os_version),
        device_type = _shell_literal(device_type),
        families = _shell_literal(_APPLE_SIMULATOR_FAMILIES[platform]),
        ranking = _shell_literal(_APPLE_SIMULATOR_RANKING),
    ) + _apple_simulator_selection_script(xcrun, platform, device_type, os_version)

def _apple_ui_test_install_script(xcrun, bundle_id, app_path):
    return """{xcrun} simctl terminate "$simulator_id" {bundle_id} >/dev/null 2>&1 || true
{xcrun} simctl uninstall "$simulator_id" {bundle_id} >/dev/null 2>&1 || true
{xcrun} simctl install "$simulator_id" {app_path}
""".format(
        xcrun = _shell_literal(xcrun),
        bundle_id = _shell_literal(bundle_id),
        app_path = _shell_literal(app_path),
    )

def _apple_test_source_cases_awk():
    return """
function token(word, suite) {
    display_state = 0
    if (word == "func") {
        function_name = 1
        type_name = 0
        pending_suite = ""
    } else if (function_name) {
        suite = depth ? suites[depth] : file_suite
        if (!functions[depth] && (test_attribute || word ~ /^test/))
            printf "%s%c%s%c%s%c", suite, 9, word, 9, display, 10
        display = ""
        function_name = 0
        test_attribute = 0
        pending_function = 1
    } else if (type_name) {
        pending_suite = word
        type_name = 0
    } else if (word == "class" || word == "struct" || word == "actor" || word == "enum" || word == "extension") {
        type_name = 1
    } else if (attribute && word == "Test") {
        test_attribute = 1
        display_state = 1
    }
    attribute = 0
}
BEGIN {
    quote = sprintf("%c", 34)
    slash = sprintf("%c", 92)
    suites[0] = file_suite
}
{
    for (i = 1; i <= length($0); i++) {
        char = substr($0, i, 1)
        pair = substr($0, i, 2)
        triple = substr($0, i, 3)
        if (comment) {
            if (pair == "/*") { comment++; i++ }
            else if (pair == "*/") { comment--; i++ }
            continue
        }
        if (multiline) {
            if (triple == quote quote quote) { multiline = 0; i += 2 }
            continue
        }
        if (string) {
            # A plain `@Test("…")` literal is the name Swift Testing reports;
            # escapes and interpolation are left unmatched.
            if (char == slash) { i++; capture = 0 }
            else if (char == quote) {
                string = 0
                if (capture) display = display_buffer
                capture = 0
            }
            else if (capture) display_buffer = display_buffer char
            continue
        }
        if (char ~ /[A-Za-z0-9_]/) {
            word = word char
            continue
        }
        if (word != "") { token(word); word = "" }
        if (pair == "//") break
        if (pair == "/*") { comment = 1; i++; continue }
        if (triple == quote quote quote) { multiline = 1; i += 2; continue }
        if (display_state == 1 && char == "(") { display_state = 2; continue }
        if (char == quote) {
            string = 1
            capture = display_state == 2
            display_buffer = ""
            display_state = 0
            continue
        }
        if (display_state && char !~ /[ \t]/) display_state = 0
        if (char == "@") attribute = 1
        else if (char == "{") {
            suites[depth + 1] = pending_suite != "" ? pending_suite : suites[depth]
            functions[depth + 1] = functions[depth] || pending_function
            depth++
            pending_suite = ""
            pending_function = 0
        } else if (char == "}") {
            if (depth) depth--
            pending_suite = ""
            pending_function = 0
        }
    }
    if (word != "") { token(word); word = "" }
}
"""

def _apple_test_cases_script(swift_srcs, cases_file, target, runner_type, selectors = [], awk = "awk"):
    # List every test case from the bundle's sources into `cases_file` as the
    # `cases` array of the normalized results. The case `id` embeds the
    # `Suite/method` selector after `{target}::` so the sharded re-run can turn a
    # unit id back into an `-XCTest` selector. XCTest methods (`func testX`) take
    # their enclosing `XCTestCase` subclass as the suite; Swift Testing
    # functions (`@Test func x`) take their enclosing type, defaulting to the
    # file name for free functions.
    #
    # Reading a declaration says a case exists, never that it ran or how it
    # ended: source can compile away behind a condition, and a runner can
    # filter, skip, or never reach it. Every case listed here is therefore
    # `unknown`, and the run's own exit status carries the outcome. A runner
    # that reports per-case results does not come through here at all.
    specs = _shell_words(swift_srcs)
    selected_cases = _shell_words(selectors)
    return """total=0
cases_file={cases_file}
: > "$cases_file"
emit_case() {{
  case_name="$1"
  case_suite="$2"
  case_file="$3"
  case_display="$4"
  if [ {selector_count} -gt 0 ]; then
    selected=false
    selector="$case_suite/$case_name"
    for selected_case in {selected_cases}; do
      if [ "$selector" = "$selected_case" ]; then
        selected=true
        break
      fi
    done
    [ "$selected" = true ] || return 0
  fi
  case_status=unknown
  total=$((total + 1))
  if [ "$total" -gt 1 ]; then printf ',\n' >> "$cases_file"; fi
  display_metadata=""
  if [ -n "$case_display" ]; then display_metadata=',"display_name":"'"$case_display"'"'; fi
  printf '{{"id":"%s::%s/%s","name":"%s","suite":"%s","file":"%s","status":"%s","attempts":[{{"status":"%s"}}],"runner_metadata":{{"runner":"%s"%s}}}}' "{target}" "$case_suite" "$case_name" "$case_name" "$case_suite" "$case_file" "$case_status" "$case_status" "{runner_type}" "$display_metadata" >> "$cases_file"
}}
for spec in {specs}; do
  [ -f "$spec" ] || continue
  file_suite=${{spec%.swift}}
  file_suite=${{file_suite##*/}}
  {awk} -v file_suite="$file_suite" '{source_parser}' "$spec" > "$cases_file.discovered" || exit 1
  while IFS="$(printf '\\t')" read -r suite name display; do
    emit_case "$name" "$suite" "$spec" "$display"
  done < "$cases_file.discovered"
done
""".format(
        cases_file = _shell_literal(cases_file),
        awk = _shell_literal(awk),
        source_parser = _apple_test_source_cases_awk(),
        specs = specs,
        selector_count = len(selectors),
        selected_cases = selected_cases,
        target = target,
        runner_type = runner_type,
    )

def _apple_test_results_awk():
    return """
function field(record, name, marker, start, rest, stop) {
    marker = "\\"" name "\\":\\""
    start = index(record, marker)
    if (!start) return ""
    rest = substr(record, start + length(marker))
    stop = index(rest, "\\"")
    return stop ? substr(rest, 1, stop - 1) : ""
}
function quoted(value, result, i, char, slash) {
    slash = sprintf("%c", 92)
    result = "\\""
    for (i = 1; i <= length(value); i++) {
        char = substr(value, i, 1)
        if (char == slash || char == "\\"") result = result slash char
        else if (char == "\\t") result = result slash "t"
        else if (char == "\\r") result = result slash "r"
        else result = result char
    }
    return result "\\""
}
function severity(status) {
    return status == "failed" ? 3 : (status == "passed" ? 2 : (status == "skipped" ? 1 : 0))
}
function observe(name, suite, status, duration, framework, native_name, declaration, key, source_index, omit_file) {
    key = suite "/" name
    if (!observed_key[framework, key, native_name]++) observed_count[framework]++
    source_index = source_by_key[key]
    if (source_index) {
        if (!observed_status[source_index]) observed_name[source_index] = native_name
        else if (observed_name[source_index] != native_name) ambiguous_name[source_index] = 1
        if (declaration != "") {
            omit_file = display_multiple_files[native_name]
        } else if (framework == "swift_testing") {
            if (untitled_record[source_index] != "") {
                declaration = untitled_record[source_index]
                omit_file = untitled_multiple_files[source_index]
            } else {
                ambiguous_name[source_index] = 1
                omit_file = multiple_files[source_index]
            }
        } else omit_file = multiple_files[source_index]
        if (declaration == "") declaration = source_record[source_index]
        if (generated) sub(/\\"runner\\":\\"(xctest|swift_testing)\\"/, "\\"runner\\":" quoted(framework), declaration)
        if (omit_file) sub(/,\\"file\\":\\"[^\\"]*\\"/, "", declaration)
        if (severity(status) < severity(observed_status[source_index])) return
        if (status == observed_status[source_index] && (duration + 0 < observed_duration[source_index] + 0 || (duration + 0 == observed_duration[source_index] + 0 && declaration >= observed_record[source_index]))) return
        observed_record[source_index] = declaration
        observed_status[source_index] = status
        observed_duration[source_index] = duration
        return
    }
    if (!extra_by_key[key]) {
        extra_by_key[key] = ++extra_count
        extra_name[extra_count] = name
        extra_suite[extra_count] = suite
        extra_runner[extra_count] = generated ? framework : runner
    }
    if (severity(status) > severity(extra_status[extra_by_key[key]]) || (status == extra_status[extra_by_key[key]] && duration + 0 > extra_duration[extra_by_key[key]] + 0)) {
        extra_status[extra_by_key[key]] = status
        extra_duration[extra_by_key[key]] = duration
    }
}
function duration_millis(record, duration) {
    duration = record
    sub(/^.*(\\(| after )/, "", duration)
    sub(/ seconds.*$/, "", duration)
    return sprintf("%.0f", (duration + 0) * 1000)
}
function count(status) {
    if (status == "passed") passed++
    else if (status == "failed") failed++
    else if (status == "skipped") skipped++
    else unknown++
}
function output(record) {
    if (total++) printf ",\\n"
    printf "%s", record
}
FILENAME == source_file {
    if (!index($0, "\\"id\\":\\"")) next
    record = $0
    sub(/^[[:space:],]+/, "", record)
    sub(/[[:space:],]+$/, "", record)
    id = field(record, "id")
    name = field(record, "name")
    suite = field(record, "suite")
    if (id == "" || name == "") next
    source_index = source_by_key[suite "/" name]
    if (!source_index) {
        source_index = ++source_count
        source_record[source_index] = record
        source_by_key[suite "/" name] = source_index
        source_name[name] = source_index
        name_count[name]++
    }
    display = field(record, "display_name")
    file = field(record, "file")
    if (file != field(source_record[source_index], "file")) multiple_files[source_index] = 1
    if (display == "") {
        if (untitled_record[source_index] == "") untitled_record[source_index] = record
        else if (file != field(untitled_record[source_index], "file")) untitled_multiple_files[source_index] = 1
    } else if (!(display SUBSEP source_index in display_seen)) {
        display_seen[display, source_index] = 1
        display_record[display] = record
        display_count[display]++
    } else if (display_count[display] == 1 && file != field(display_record[display], "file")) {
        display_multiple_files["\\"" display "\\""] = 1
    }
    next
}
{
    line = $0
    if ((index(line, "Test Suite " sprintf("%c", 39) "All tests" sprintf("%c", 39) " ") || index(line, "Test Suite " sprintf("%c", 39) "Selected tests" sprintf("%c", 39) " ")) && line ~ / (passed|failed) at /) {
        complete_suite = 1
        next
    }
    if (complete_suite) {
        if ($1 == "Executed" && $2 ~ /^[0-9]+$/ && ($3 == "tests," || $3 == "test,")) {
            xctest_summary = 1
            xctest_count = $2 + 0
        }
        complete_suite = 0
    }
    swift_summary_start = index(line, " Test run with ")
    if (swift_summary_start && substr(line, swift_summary_start + 15) ~ /^[0-9]+ tests?( in [0-9]+ suites?)? (passed|failed) after /) {
        swift_summary = 1
        swift_count = substr(line, swift_summary_start + 15) + 0
        next
    }
    suite_marker = index(line, " Suite ")
    test_marker = index(line, " Test ")
    if (suite_marker && (!test_marker || test_marker > suite_marker)) {
        suite = substr(line, suite_marker + 7)
        if (index(line, " started.")) {
            sub(/ started\\.$/, "", suite)
            active_suite[suite] = 1
        } else if (index(line, " passed after ") || index(line, " failed after ")) {
            sub(/ (passed|failed) after .*$/, "", suite)
            delete active_suite[suite]
        } else if (suite ~ / skipped([.:]|$)/) {
            swift_suite_skipped = 1
        }
        next
    }
    if (index(line, "Test Case ") && (index(line, " passed (") || index(line, " failed (") || index(line, " skipped ("))) {
        start = index(line, "-[")
        if (!start) next
        identity = substr(line, start + 2)
        sub(/].*$/, "", identity)
        split(identity, parts, " ")
        suite = parts[1]
        sub(/^.*\\./, "", suite)
        name = parts[2]
        if (name == "") next
        status = index(line, " passed (") ? "passed" : (index(line, " failed (") ? "failed" : "skipped")
        observe(name, suite, status, duration_millis(line), "xctest")
        next
    }
    if (!test_marker) next
    name = substr(line, test_marker + 6)
    quoted_name = name ~ /^"/
    if (!quoted_name && match(name, /^([^ `]|`[^`]+`)+ skipped([.]$|:)/)) {
        outcome_start = RLENGTH - length("skipped:")
    } else {
        if (!match(name, / (passed|failed) after [0-9.]+ seconds?( with [^"]*)?[.]$/) &&
            !(quoted_name && match(name, / skipped([.]$|: ".*"$)/))) next
        outcome_start = RSTART
    }
    status = substr(name, outcome_start + 1)
    sub(/[^a-z].*$/, "", status)
    if (quoted_name && status == "skipped" && substr(name, outcome_start + 1) ~ /" skipped: "/) next
    name = substr(name, 1, outcome_start - 1)
    sub(/ with [0-9]+ test cases?$/, "", name)
    if (quoted_name && name !~ /^".*"$/) next
    native_name = name
    sub(/\\([^()]*\\)$/, "", name)
    if (name ~ /^run with /) next
    if (name == "") next
    if (name ~ /^".*"$/ && display_count[substr(name, 2, length(name) - 2)] == 1) {
        declaration = display_record[substr(name, 2, length(name) - 2)]
        observe(field(declaration, "name"), field(declaration, "suite"), status, duration_millis(line), "swift_testing", native_name, declaration)
        next
    }
    source_index = source_name[name]
    suite = "Swift Testing"
    if (source_index && name_count[name] == 1) suite = field(source_record[source_index], "suite")
    else {
        matching_suite = ""
        for (candidate in active_suite) {
            if (source_by_key[candidate "/" name]) {
                if (matching_suite != "") {
                    matching_suite = ""
                    break
                }
                matching_suite = candidate
            }
        }
        if (matching_suite != "") suite = matching_suite
    }
    observe(name, suite, status, duration_millis(line), "swift_testing", native_name)
}
END {
    needs_swift_summary = generated || runner == "swift_testing"
    complete_inventory = xctest_summary && xctest_count == observed_count["xctest"] && (!needs_swift_summary || swift_summary) && swift_count == observed_count["swift_testing"] && !swift_suite_skipped
    if (generated && (observed_count["swift_testing"] || observed_count["xctest"])) runner = observed_count["swift_testing"] ? "swift_testing" : "xctest"
    for (i = 1; i <= source_count; i++) {
        record = source_record[i]
        status = observed_status[i]
        if (status == "" && complete_inventory) continue
        if (status == "") status = "unknown"
        else {
            record = observed_record[i]
            if (ambiguous_name[i]) sub(/,\\"display_name\\":\\"[^\\"]*\\"/, "", record)
            gsub(/\\"status\\":\\"unknown\\"/, "\\"status\\":\\"" status "\\"", record)
            sub(/\\"attempts\\":\\[\\{/, "\\"attempts\\":[{\\"duration_ms\\":" observed_duration[i] ",", record)
        }
        output(record)
        count(status)
    }
    for (i = 1; i <= extra_count; i++) {
        name = extra_name[i]
        suite = extra_suite[i]
        status = extra_status[i]
        duration = extra_duration[i]
        record = "{\\"id\\":" quoted(target "::" suite "/" name) ",\\"name\\":" quoted(name) ",\\"suite\\":" quoted(suite) ",\\"status\\":" quoted(status) ",\\"attempts\\":[{\\"status\\":" quoted(status) ",\\"duration_ms\\":" duration "}],\\"runner_metadata\\":{\\"runner\\":" quoted(extra_runner[i]) "}}"
        output(record)
        count(status)
    }
    printf "%d %d %d %d %d %s\\n", total, passed, failed, skipped, unknown, runner > counts_file
}
"""

def _apple_test_report_script(swift_srcs, cases_file, target, runner_type, selectors = [], awk = "awk", generated = False):
    return """{cases_script}
if [ "$status" -eq 0 ]; then run_status=passed; else run_status=failed; fi
normalized_cases="$cases_file.observed"
counts_file="$cases_file.counts"
{awk} -v source_file="$cases_file" -v counts_file="$counts_file" -v target={target_literal} -v runner={runner_literal} -v generated={generated} '{parser}' "$cases_file" "$log" > "$normalized_cases" || exit 1
read -r total passed failed skipped unknown runner < "$counts_file"
{{
  printf '{{"schema":"struo.test_results.v1","target":"%s","runner":{{"type":"%s","metadata":{{}}}},"status":"%s","summary":{{"total":%s,"passed":%s,"failed":%s,"skipped":%s,"flaky":0}},"cases":[' "{target}" "$runner" "$run_status" "$total" "$passed" "$failed" "$skipped"
  cat "$normalized_cases"
  printf '],"artifacts":{{"logs":["%s"],"native_results":["%s"]}}}}\n' "$log" "$native_results"
}} > "$results"
""".format(
        cases_script = _apple_test_cases_script(swift_srcs, cases_file, target, runner_type, selectors, awk),
        cases_file = _shell_literal(cases_file),
        awk = _shell_literal(awk),
        target_literal = _shell_literal(target),
        runner_literal = _shell_literal(runner_type),
        generated = 1 if generated else 0,
        parser = _apple_test_results_awk(),
        target = target,
    )

def _apple_test_info(ctx, runner_type, command_argv, command_env, labels, results, log, native_results):
    return {
        "schema": "struo.test_info.v1",
        "target": ctx["label"]["id"],
        "runner": {
            "type": runner_type,
            "display_name": "Swift Testing" if runner_type == "swift_testing" else "XCTest",
            "metadata": {},
        },
        "command": {
            "argv": command_argv,
            "env": command_env,
            "cwd": ".",
        },
        "outputs": {
            "results": results,
            "logs": [log],
            "native_results": [native_results],
            "coverage": [],
        },
        # Both runners list their cases from the normalized results the runner
        # writes, and both accept a case subset through `-XCTest` selectors, so
        # a bundle can be sharded case by case. Once a project's test bundles
        # each shard by case, `struo test` fans the whole group of bundles into
        # one batch per case for parallel and remote execution.
        "listing": {
            "supported": True,
            "strategy": "normalized_results",
        },
        "filtering": {
            "case_filtering": "runner_args",
        },
        "sharding": {
            "supported": True,
            "granularity": "case",
        },
        "retries": {
            "supported": False,
            "default_attempts": 1,
        },
        "execution": {
            "cacheable": True,
            "run_from_workspace_root": True,
        },
        "labels": labels,
        "metadata": {},
    }

def _apple_library_impl(ctx):
    attrs = _resolve_attrs(ctx, ctx["attr"], ctx["label"]["id"], ["module_name"])
    platform = attrs["platform"]
    minimum_os = attrs.get("minimum_os") or "13.0"
    target_sdk_version = attrs.get("target_sdk_version") or minimum_os
    sdk_variant = attrs.get("sdk_variant") or "simulator"
    xcode_developer_dir = attrs.get("xcode_developer_dir") or ""
    # A product name may contain spaces; the Swift module name must be a valid
    # identifier, so normalize it the way Xcode derives PRODUCT_MODULE_NAME.
    module_name = _apple_swift_module_name(attrs.get("module_name") or ctx["label"]["name"])
    sdk_frameworks = attrs.get("sdk_frameworks") or []
    weak_sdk_frameworks = attrs.get("weak_sdk_frameworks") or []
    sdk_dylibs = attrs.get("sdk_dylibs") or []
    linkopts = attrs.get("linkopts") or []
    swift_flags = _apple_xcode_compiler_flags(ctx, attrs, "swift_flags")
    swift_response_inputs = []
    if attrs.get("_xcode_batch_swift_framework"):
        _, swift_response_inputs = _apple_expand_xcode_response(swift_flags)
    clang_flags = _apple_xcode_compiler_flags(ctx, attrs, "clang_flags")
    xcode_warning_flags = {
        language: json_decode(flags)
        for language, flags in (attrs.get("_xcode_clang_warning_flags") or {}).items()
    }
    per_source_clang_flags = attrs.get("per_source_clang_flags") or {}
    defines = attrs.get("defines") or []
    swift_defines = _unique(defines + (attrs.get("swift_defines") or []))
    clang_defines = _unique(defines + (attrs.get("clang_defines") or []))
    enable_testing = attrs.get("enable_testing") or False
    deps = _apple_native_deps(ctx)
    _validate_apple_native_deps(deps, ctx["label"]["id"])
    swift_testing = attrs.get("swift_testing") or any([dep.get("swift_testing") for dep in deps])
    xctest_support = attrs.get("xctest_support") or any([dep.get("xctest_support") for dep in deps])
    library_evolution = attrs.get("library_evolution") or False
    emit_dsym = attrs.get("emit_dsym") or False
    alwayslink = attrs.get("alwayslink") or False
    resources = attrs.get("resources") or []
    structured_resources = attrs.get("structured_resources") or []
    resource_bundle_name = attrs.get("resource_bundle_name") or ""
    resource_bundle_id = attrs.get("resource_bundle_id") or ""
    exported_deps = attrs.get("exported_deps") or []
    bridging_header = attrs.get("bridging_header") or ""
    prefix_header = attrs.get("prefix_header") or ""
    exported_headers = attrs.get("exported_headers") or []
    exported_header_dirs = attrs.get("exported_header_dirs") or []
    private_header_dirs = attrs.get("private_header_dirs") or []
    enable_modules = attrs.get("enable_modules") or False
    authored_modulemap = attrs.get("modulemap") or ""
    declared_modulemap_headers = [_package_relative(ctx, path) for path in (attrs.get("modulemap_headers") or [])]
    auxiliary_modulemaps = [_package_relative(ctx, path) for path in (attrs.get("auxiliary_modulemaps") or [])]

    generated_srcs = _apple_run_prebuild_actions(ctx, attrs)
    all_srcs = _unique(glob(ctx["srcs"]) + _apple_declared_source_paths(ctx) + generated_srcs)
    swift_srcs = _filter_swift_sources(all_srcs)
    objc_srcs = _filter_objc_sources(all_srcs)
    c_srcs = _filter_c_sources(all_srcs)
    cxx_srcs = _filter_cxx_sources(all_srcs)
    assembly_srcs = _filter_assembly_sources(all_srcs)
    has_sources = bool(swift_srcs or objc_srcs or c_srcs or cxx_srcs or assembly_srcs)
    if not has_sources and not attrs.get("_xcode_package_wrapper"):
        fail("apple_library " + ctx["label"]["id"] + " has no compilable sources (.swift/.m/.mm/.c/.cc/.cpp/.cxx/.s/.S)")

    archs_attr = attrs.get("archs") or []
    archs = archs_attr if len(archs_attr) > 0 else [_apple_default_arch(platform, sdk_variant)]
    _reject_multi_arch_selects(ctx["attr"], ctx["label"]["id"], archs)
    mac_catalyst = attrs.get("mac_catalyst") or False
    if mac_catalyst and platform != "macos" and platform != "macosx":
        fail("apple_library " + ctx["label"]["id"] + " sets mac_catalyst = true but platform = `" + platform + "`; mac_catalyst requires platform = macos")
    is_universal = len(archs) > 1

    swiftc = _resolve_swiftc(platform, sdk_variant, xcode_developer_dir)
    testing_framework_dir = ""
    testing_usr_lib_dir = ""
    testing_macros_plugin = ""
    testing_library_dir = ""
    generated_test_imports = attrs.get("_xcode_generated_test_imports")
    if swift_testing or xctest_support or generated_test_imports:
        if xcode_developer_dir and not swiftc.get("toolchain"):
            testing_platform_path = _developer_platform_path(xcode_developer_dir, swiftc["sdk_name"])
        else:
            testing_platform_path = _apple_sdk_platform_path(swiftc)
        testing_framework_dir = testing_platform_path + "/Developer/Library/Frameworks"
        testing_usr_lib_dir = testing_platform_path + "/Developer/usr/lib"
    if swift_testing:
        testing_macros_plugin = _swift_testing_macros_plugin(swiftc["swiftc_path"])
        testing_library_dir = _swift_testing_library_dir(swiftc["swiftc_path"], swiftc["sdk_name"])
    archive = declare_output(module_name + ".a") if has_sources else ""
    own_archives = [archive] if archive else []

    # Split deps into compile-visible (exported) and link-only.
    # exported_deps entries come straight from `[target.attrs]` and may
    # be `./Sibling`, `../web/Common`, or already root-relative; we
    # normalise each one to the absolute id format `dep["label_id"]`
    # carries so the membership check works regardless of how the
    # manifest author wrote the reference.
    package = ctx["label"]["package"]
    exported_dep_ids = {}
    for ref in exported_deps:
        exported_dep_ids[_resolve_dep_ref(ref, package)] = True
    exported_dep_indices = []
    for index, dep in enumerate(deps):
        dep_label = dep.get("label_id")
        if dep_label and dep_label in exported_dep_ids:
            exported_dep_indices.append(index)

    compile_swiftmodule_dirs = []
    for dep in deps:
        for dir in dep.get("transitive_swiftmodule_dirs") or []:
            if dir != ctx["build_dir"] and dir not in compile_swiftmodule_dirs:
                compile_swiftmodule_dirs.append(dir)
    compile_swiftmodule_inputs = _apple_collect_swiftmodule_inputs(deps)

    # Compile-visible header dirs: direct deps' exported headers'
    # parent directories. Used as `-I` flags for both clang and
    # swiftc's `-Xcc -I` (so Swift can see ObjC types via the
    # bridging header or import path).
    compile_header_dirs = []
    for dep in deps:
        for h in dep.get("transitive_exported_header_dirs") or []:
            if h not in compile_header_dirs:
                compile_header_dirs.append(h)
    dep_modulemaps = []
    for dep in deps:
        for m in dep.get("transitive_modulemaps") or []:
            if m not in dep_modulemaps:
                dep_modulemaps.append(m)
    compile_modulemap_dirs = []
    for modulemap in dep_modulemaps:
        modulemap_dir = _parent_dir(modulemap)
        if modulemap_dir and modulemap_dir not in compile_modulemap_dirs:
            compile_modulemap_dirs.append(modulemap_dir)
    dep_hmaps = []
    for dep in deps:
        for h in dep.get("transitive_hmaps") or []:
            if h not in dep_hmaps:
                dep_hmaps.append(h)
    plugin_dylibs, plugin_executables = _apple_collect_swift_plugins(deps)
    compile_framework_bundles = _apple_collect_link_framework_bundles(deps)
    compile_framework_search_dirs = []
    compile_framework_files = []
    compile_vfs_overlays = []
    for bundle in compile_framework_bundles:
        framework_parent = _parent_dir(bundle["path"])
        if framework_parent and framework_parent not in compile_framework_search_dirs:
            compile_framework_search_dirs.append(framework_parent)
        for file in _apple_framework_compile_files(bundle):
            if file not in compile_framework_files:
                compile_framework_files.append(file)
    for dep in deps:
        for framework_dir in dep.get("transitive_framework_search_dirs") or []:
            if framework_dir and framework_dir not in compile_framework_search_dirs:
                compile_framework_search_dirs.append(framework_dir)
        for file in dep.get("transitive_framework_files") or []:
            if file and file not in compile_framework_files:
                compile_framework_files.append(file)
        for file in dep.get("transitive_generated_headers") or []:
            if file not in compile_framework_files:
                compile_framework_files.append(file)
        for file in dep.get("transitive_exported_headers") or []:
            if file not in compile_framework_files:
                compile_framework_files.append(file)
        for overlay in dep.get("transitive_vfs_overlays") or []:
            if overlay and overlay not in compile_vfs_overlays:
                compile_vfs_overlays.append(overlay)

    compile_framework_binaries = _apple_framework_binary_inputs(deps)

    # Own exported headers as workspace-relative paths, plus the
    # dirs we expose to consumers.
    own_exported_headers = [_apple_external_input(ctx, _package_relative(ctx, h)) for h in exported_headers]
    own_exported_header_dirs = _unique_dirs(own_exported_headers)
    auxiliary_modulemap_headers = []
    for auxiliary_modulemap in auxiliary_modulemaps:
        auxiliary_dir = _parent_dir(auxiliary_modulemap)
        if auxiliary_dir and auxiliary_dir not in own_exported_header_dirs:
            own_exported_header_dirs.append(auxiliary_dir)
        for header in glob([auxiliary_dir + "/**/*.h"]):
            if header not in auxiliary_modulemap_headers:
                auxiliary_modulemap_headers.append(header)
    for header_dir in exported_header_dirs:
        resolved_header_dir = _package_relative(ctx, header_dir)
        if resolved_header_dir and resolved_header_dir not in own_exported_header_dirs:
            own_exported_header_dirs.append(resolved_header_dir)
    own_private_header_dirs = []
    for header_dir in private_header_dirs:
        resolved_header_dir = _package_relative(ctx, header_dir)
        if resolved_header_dir and resolved_header_dir not in own_private_header_dirs:
            own_private_header_dirs.append(resolved_header_dir)
    private_inputs, explicit_headers = _apple_private_header_inputs(ctx, attrs, own_private_header_dirs)
    own_private_header_files = _unique(private_inputs + _filter_by_extensions(generated_srcs, [".h", ".hh", ".hpp", ".hxx", ".inc", ".inl", ".ipp", ".tpp", ".def"]))
    own_private_header_dirs = [_apple_compile_header_dir(ctx, header_dir) for header_dir in own_private_header_dirs]

    staged_headers = []
    staged_headers_dir = ""
    if enable_modules and len(own_exported_headers) > 0:
        staged_headers_dir = ctx["build_dir"] + "/Headers"

    # Modulemap generation: if the target exports headers AND opts into
    # clang modules, write a modulemap so consumers can `import` the
    # module without listing each header on the command line. This is
    # the minimum Buck2 and Bazel Apple implementations do; framework modules and umbrella
    # headers can layer on later.
    modulemap_path = authored_modulemap
    compile_modulemap_path = authored_modulemap
    generated_modulemap_lines = []
    generated_framework_module = False
    generated_framework_search_dir = ""
    generated_framework_root = ""
    generated_framework_overlay = ""
    authored_modulemap_headers = declared_modulemap_headers
    if authored_modulemap and not authored_modulemap.startswith("/"):
        package = ctx["label"]["package"]
        prefix = package + "/" if package else ""
        relative = authored_modulemap[len(prefix):] if authored_modulemap.startswith(prefix) else "../" * len(package.split("/")) + authored_modulemap
        modulemap_dir = _parent_dir(relative)
        authored_modulemap_headers = _unique(glob([(modulemap_dir + "/" if modulemap_dir else "") + "*.h"]) + declared_modulemap_headers)
    if authored_modulemap:
        authored_modulemap_path = authored_modulemap if authored_modulemap.startswith("/") else workspace_root() + "/" + authored_modulemap
        authored_modulemap_contents = host_file_read(authored_modulemap_path)
        if authored_modulemap_contents.strip().startswith("framework module "):
            generated_framework_module = True
            modulemap_path = declare_output(module_name + ".framework/Modules/module.modulemap")
            generated_framework_root = _parent_dir(_parent_dir(modulemap_path))
            compile_modulemap_path = declare_output("Unextended/" + module_name + ".framework/Modules/module.modulemap")
            compile_framework_root = _parent_dir(_parent_dir(compile_modulemap_path))
            generated_framework_search_dir = _parent_dir(compile_framework_root)
            copy_path(
                authored_modulemap,
                compile_modulemap_path,
                inputs = [authored_modulemap],
                identifier = "stage_unextended_framework_modulemap_" + module_name,
                source_files = _action_source_files([authored_modulemap]),
            )
            consumer_modulemap_contents = authored_modulemap_contents
            if len(swift_srcs) > 0 and not is_universal:
                consumer_modulemap_contents = consumer_modulemap_contents.rstrip() + "\nmodule " + module_name + ".Swift {\n    header \"" + module_name + "-Swift.h\"\n    requires objc\n    export *\n}\n"
            write_path(modulemap_path, consumer_modulemap_contents)
            staged_headers.extend(_apple_stage_framework_headers(
                _unique(own_exported_headers + authored_modulemap_headers),
                generated_framework_root,
                compile_framework_root,
                module_name,
            ))
        else:
            # Keep one canonical path for an authored non-framework map. Clang
            # resolves relative header entries from the map's own directory and
            # can also discover a conventional `module.modulemap` through `-I`.
            modulemap_path = authored_modulemap
            compile_modulemap_path = authored_modulemap
    if not modulemap_path and enable_modules and len(own_exported_headers) > 0:
        umbrella_header = ""
        for header in own_exported_headers:
            if _basename(header) == module_name + ".h":
                umbrella_header = header
                break
        use_umbrella = umbrella_header != ""
        generated_framework_module = use_umbrella
        if use_umbrella:
            modulemap_path = declare_output(module_name + ".framework/Modules/module.modulemap")
            framework_root = _parent_dir(_parent_dir(modulemap_path))
            generated_framework_root = framework_root
            compile_modulemap_path = declare_output("Unextended/" + module_name + ".framework/Modules/module.modulemap")
            compile_framework_root = _parent_dir(_parent_dir(compile_modulemap_path))
            generated_framework_search_dir = _parent_dir(compile_framework_root)
            staged_headers.extend(_apple_stage_framework_headers(
                own_exported_headers,
                framework_root,
                compile_framework_root,
                module_name,
            ))
        else:
            modulemap_path = declare_output("underlying.modulemap" if len(swift_srcs) > 0 and not is_universal else "module.modulemap")
            compile_modulemap_path = modulemap_path
        modulemap_lines = [("framework module " if use_umbrella else "module ") + module_name + " {"]
        if use_umbrella:
            modulemap_lines.append("    umbrella header \"" + _basename(umbrella_header) + "\"")
        else:
            for header in sorted(own_exported_headers):
                relative_header = ("../" * len(ctx["build_dir"].split("/"))) + header
                modulemap_lines.append("    header \"" + relative_header + "\"")
        modulemap_lines.append("    export *")
        if use_umbrella:
            modulemap_lines.append("    module * { export * }")
        modulemap_lines.append("}")
        modulemap_lines.append("")
        generated_modulemap_lines = modulemap_lines
        if generated_framework_module:
            write_path(compile_modulemap_path, "\n".join(modulemap_lines))
            consumer_lines = list(modulemap_lines)
            if len(swift_srcs) > 0 and not is_universal:
                consumer_lines.extend([
                    "module " + module_name + ".Swift {",
                    "    header \"" + module_name + "-Swift.h\"",
                    "    requires objc",
                    "    export *",
                    "}",
                    "",
                ])
            write_path(modulemap_path, "\n".join(consumer_lines))
        else:
            write_path(modulemap_path, "\n".join(modulemap_lines))

    if generated_framework_module:
        generated_framework_overlay = declare_output("framework-headers-overlay.yaml")
        # Paths relative to the execution root, the working directory of
        # every compile, keep the overlay the same in every checkout.
        overlay_contents = []
        for header in _unique(own_exported_headers + authored_modulemap_headers):
            overlay_contents.append({
                "type": "file",
                "name": _basename(header),
                "external-contents": header,
            })
        write_path(
            generated_framework_overlay,
            _json_encode({
                "version": 0,
                "case-sensitive": False,
                "roots": [{
                    "type": "directory",
                    "name": generated_framework_root + "/Headers",
                    "contents": overlay_contents,
                }],
            }) + "\n",
        )

    # A Swift library can be consumed by Objective-C through `@import Foo`.
    # Give a pure Swift target a Clang module that exposes the generated
    # `Foo-Swift.h`, without making its Swift compiler import that module
    # before the header exists.
    swift_interop_modulemap = ""
    if len(swift_srcs) > 0 and not modulemap_path:
        swift_interop_modulemap = declare_output("Headers/" + module_name + "/module.modulemap")
        write_path(
            swift_interop_modulemap,
            "module " + module_name + " {\n    header \"" + module_name + "-Swift.h\"\n    export *\n}\n",
        )

    swift_submodulemap = ""
    swift_submodule_replaces_modulemap = False
    if len(swift_srcs) > 0 and modulemap_path and not is_universal and not generated_framework_module:
        swift_submodulemap = declare_output("module.modulemap" if generated_modulemap_lines else "swift.modulemap")
        if generated_modulemap_lines and not generated_framework_module:
            consumer_lines = generated_modulemap_lines[:-2]
            consumer_lines.extend([
                "    module Swift {",
                "        header \"Headers/" + module_name + "/" + module_name + "-Swift.h\"",
                "        requires objc",
                "        export *",
                "    }",
                "}",
                "",
            ])
            write_path(swift_submodulemap, "\n".join(consumer_lines))
            swift_submodule_replaces_modulemap = True
        else:
            write_path(
                swift_submodulemap,
                "module " + module_name + ".Swift {\n    header \"Headers/" + module_name + "/" + module_name + "-Swift.h\"\n    requires objc\n    export *\n}\n",
            )

    # Header map generation: cover the `#include "Foo.h"` and
    # `#include <Module/Foo.h>` lookup styles that a pure modulemap
    # doesn't help with. The target's own map includes private headers
    # because its sources may use module-qualified imports for them, but
    # only exported headers flow into dependency providers. Each entry
    # is relative to the execution root so the map relocates with its inputs.
    hmap_path = ""
    if enable_modules and len(own_exported_headers) > 0:
        hmap_path = declare_output(module_name + ".hmap")
        hmap_entries = {}
        for header in own_exported_headers:
            base = _basename(header)
            hmap_entries[base] = header
            hmap_entries[module_name + "/" + base] = header
        # A recursive root scan tracks inputs, not membership in the target.
        mapped_headers = own_private_header_files
        if explicit_headers and ("." in own_private_header_dirs or ctx["label"]["package"] in own_private_header_dirs):
            members = {path: True for path in explicit_headers + generated_srcs}
            mapped_headers = [
                header
                for header in own_private_header_files
                if header in members or _parent_dir(header) in own_private_header_dirs
            ]
        for header in mapped_headers:
            if host_symlink_target(workspace_root() + "/" + header) and host_directory_exists(workspace_root() + "/" + header):
                continue
            base = _basename(header)
            if base not in hmap_entries:
                hmap_entries[base] = header
            module_key = module_name + "/" + base
            if module_key not in hmap_entries:
                hmap_entries[module_key] = header
        if len(swift_srcs) > 0 and staged_headers_dir:
            generated_swift_header = (generated_framework_root + "/Headers/" + module_name + "-Swift.h") if generated_framework_module else (staged_headers_dir + "/" + module_name + "/" + module_name + "-Swift.h")
            hmap_entries[module_name + "/" + module_name + "-Swift.h"] = generated_swift_header
        _write_hmap(hmap_path, hmap_entries)

    project_quote_map, project_header_inputs = _apple_project_quote_map(ctx, attrs)
    swift_quote_map = "" if attrs.get("project_quote_headers_clang_only") else project_quote_map

    exported_deps_records = [deps[i] for i in exported_dep_indices]
    transitive_swiftmodule_dirs = _collect_transitive(
        exported_deps_records,
        "transitive_swiftmodule_dirs",
        [ctx["build_dir"]] if len(swift_srcs) > 0 else [],
    )
    transitive_exported_header_dirs = _collect_transitive(
        exported_deps_records,
        "transitive_exported_header_dirs",
        own_exported_header_dirs,
    )
    transitive_exported_headers = _collect_transitive(
        exported_deps_records,
        "transitive_exported_headers",
        _unique(own_exported_headers + ([] if generated_framework_module else authored_modulemap_headers)),
    )
    own_modulemaps = ([] if generated_framework_module else (([swift_submodulemap] if swift_submodule_replaces_modulemap else ([modulemap_path] + ([swift_submodulemap] if swift_submodulemap else []))) if modulemap_path else ([swift_interop_modulemap] if swift_interop_modulemap else []))) + auxiliary_modulemaps
    transitive_modulemaps = _collect_transitive(
        exported_deps_records,
        "transitive_modulemaps",
        own_modulemaps,
    )
    transitive_hmaps = _collect_transitive(
        exported_deps_records,
        "transitive_hmaps",
        [hmap_path] if hmap_path and not generated_framework_module else [],
    )
    transitive_archives = _collect_transitive(deps, "transitive_archives", own_archives)
    # Xcode links with `-fobjc-link-runtime`, which adds Foundation for
    # Objective-C objects that carry no autolink entries, such as
    # Objective-C++ compiled without C++ modules.
    uses_objc_runtime = [src for src in objc_srcs if _apple_clang_language(attrs, src, "objective-c").startswith("objective-c")] or [src for src in c_srcs + cxx_srcs if _apple_clang_language(attrs, src, "c").startswith("objective-c")]
    transitive_sdk_frameworks = _collect_transitive(deps, "transitive_sdk_frameworks", _unique(sdk_frameworks + (["Foundation"] if uses_objc_runtime else [])))
    transitive_weak_sdk_frameworks = _collect_transitive(deps, "transitive_weak_sdk_frameworks", weak_sdk_frameworks)
    uses_cxx_runtime = [src for src in c_srcs + cxx_srcs + objc_srcs if _apple_clang_language(attrs, src, "c++" if src in cxx_srcs or src.endswith(".mm") else "c").endswith("++")]
    transitive_sdk_dylibs = _collect_transitive(deps, "transitive_sdk_dylibs", _unique(sdk_dylibs + (["c++"] if uses_cxx_runtime else [])))
    transitive_linkopts = _apple_collect_transitive_linkopts(deps, linkopts)
    transitive_plugin_dylibs = _collect_transitive(deps, "transitive_plugin_dylibs", plugin_dylibs)
    transitive_plugin_executables = _collect_transitive(deps, "transitive_plugin_executables", plugin_executables)
    transitive_defines = _collect_transitive(deps, "transitive_defines", defines)
    transitive_alwayslink_archives = _collect_transitive(deps, "transitive_alwayslink_archives", own_archives if alwayslink else [])
    transitive_link_framework_bundles = _apple_collect_link_framework_bundles(deps)
    transitive_framework_bundles = _apple_collect_runtime_framework_bundles(deps)

    # --- Per-arch compile pipeline -----------------------------------
    # When a target requests a single architecture (the default,
    # `host_arch()`), the per-arch archive is the final archive
    # directly and no lipo step runs. With more than one arch each
    # compile emits a per-arch archive and a final `lipo -create`
    # action combines them.
    swift_only = len(objc_srcs) == 0 and len(c_srcs) == 0 and len(cxx_srcs) == 0 and len(assembly_srcs) == 0
    clang_framework_files = _apple_clang_framework_inputs(deps, compile_framework_files) if not swift_only else []
    split_swift_module = (
        attrs.get("_xcode_batch_swift_framework") and
        not attrs.get("explicit_modules") and
        _apple_swift_link_uses_batch(swift_flags, swift_srcs) and
        _apple_swift_can_split_framework(swift_flags)
    )
    per_arch_archives = []
    swiftmodule_outputs = []
    swift_objc_header_holder = [""]

    def _compile_for_arch(arch):
        triple = _apple_triple(platform, target_sdk_version, sdk_variant, arch, mac_catalyst)
        arch_suffix = "-" + arch if is_universal else ""

        per_arch_archive = declare_output(module_name + arch_suffix + ".a") if is_universal else archive
        if is_universal:
            swiftmodule = declare_output(module_name + ".swiftmodule/" + arch + ".swiftmodule") if len(swift_srcs) > 0 else ""
            swiftdoc = declare_output(module_name + ".swiftmodule/" + arch + ".swiftdoc") if len(swift_srcs) > 0 else ""
        else:
            swiftmodule = declare_output(module_name + ".swiftmodule") if len(swift_srcs) > 0 else ""
            swiftdoc = declare_output(module_name + ".swiftdoc") if len(swift_srcs) > 0 else ""
        swift_module_sidecars = _apple_swift_module_sidecars(swiftmodule) if swiftmodule else []
        if swiftmodule:
            swiftmodule_outputs.append(swiftmodule)
        swift_objc_header = declare_output((module_name + ".framework/Headers/" + module_name + arch_suffix + "-Swift.h") if generated_framework_module else (("Headers/" + module_name + "/" + module_name + arch_suffix + "-Swift.h") if (staged_headers_dir or swift_interop_modulemap) else (module_name + arch_suffix + "-Swift.h"))) if len(swift_srcs) > 0 else ""
        swift_objc_header_holder[0] = swift_objc_header

        # Swift output: per_arch_archive for swift-only, else
        # an intermediate that libtool merges with the clang objects.
        swift_archive = per_arch_archive if swift_only else (declare_output(module_name + "-swift" + arch_suffix + ".a") if len(swift_srcs) > 0 else "")

        if len(swift_srcs) > 0:
            swift_base_argv = list(swiftc["argv"]) + [
                "-module-name",
                module_name,
                "-target",
                triple,
                "-avoid-emit-module-source-info",
            ]
            # Mixed-language targets compile Objective-C against Swift's
            # generated compatibility header. In library parsing mode Swift
            # omits internal `@objc` declarations from that header, even
            # though they are valid collaborators within the same target.
            # Swift-only libraries retain library parsing semantics.
            if swift_only:
                swift_base_argv.append("-parse-as-library")
            if emit_dsym:
                swift_base_argv.append("-g")
            if enable_testing:
                swift_base_argv.append("-enable-testing")
            if library_evolution:
                swift_base_argv.append("-enable-library-evolution")
            if bridging_header:
                swift_base_argv.extend(["-import-objc-header", _apple_external_input(ctx, _package_relative(ctx, bridging_header))])
            if compile_modulemap_path and not bridging_header:
                swift_base_argv.append("-import-underlying-module")
            if generated_framework_module:
                swift_base_argv.append("-explicit-module-build")
            for framework in sdk_frameworks:
                swift_base_argv.extend(["-framework", framework])
            for framework in weak_sdk_frameworks:
                _apple_append_weak_framework(swift_base_argv, framework)
            for dep_dir in compile_swiftmodule_dirs:
                swift_base_argv.extend(["-I", dep_dir])
            for modulemap_dir in compile_modulemap_dirs:
                swift_base_argv.extend(["-I", modulemap_dir])
            for framework_dir in compile_framework_search_dirs:
                swift_base_argv.extend(["-F", framework_dir])
            _apple_disable_static_framework_autolinking(swift_base_argv, compile_framework_bundles, deps)
            if generated_framework_module:
                swift_base_argv.extend(["-F", generated_framework_search_dir])
            if swift_testing:
                swift_base_argv.extend(_apple_swift_testing_compile_flags(testing_library_dir, testing_framework_dir, testing_macros_plugin))
            elif generated_test_imports:
                swift_base_argv.extend(["-F", testing_framework_dir, "-I", testing_usr_lib_dir, "-load-plugin-library", _swift_testing_macros_plugin(swiftc["swiftc_path"])])
            if xctest_support:
                swift_base_argv.extend(["-F", testing_framework_dir, "-I", testing_usr_lib_dir, "-L", testing_usr_lib_dir, "-framework", "XCTest", "-lXCTestSwiftSupport"])
            # Header search paths flow through `-Xcc -I` so swiftc's
            # underlying Clang invocation (for bridging headers + ObjC
            # interop) can locate dep headers.
            swift_base_argv.extend(_apple_header_search_flags(
                compile_header_dirs + own_private_header_dirs,
                ([hmap_path] if hmap_path and not generated_framework_module else []) + dep_hmaps,
                swift = True,
                quote_map = swift_quote_map,
            ))
            # Feed each dep's modulemap to swiftc's underlying Clang so
            # `import` of a clang-module dep resolves without manual
            # `-fmodule-map-file` from the user.
            if compile_modulemap_path and not generated_framework_module and not bridging_header:
                swift_base_argv.extend(["-Xcc", "-fmodule-map-file=" + compile_modulemap_path])
            for mmap in auxiliary_modulemaps:
                swift_base_argv.extend(["-Xcc", "-fmodule-map-file=" + mmap])
            for mmap in dep_modulemaps:
                swift_base_argv.extend(["-Xcc", "-fmodule-map-file=" + mmap])
            for overlay in compile_vfs_overlays:
                swift_base_argv.extend(["-Xcc", "-ivfsoverlay", "-Xcc", overlay])
            if enable_modules:
                swift_base_argv.extend(["-Xcc", "-fmodules"])
            _apple_add_swift_plugin_args(swift_base_argv, plugin_dylibs, plugin_executables)
            for define in swift_defines:
                swift_base_argv.extend(["-D", define])
            for define in clang_defines:
                swift_base_argv.extend(["-Xcc", "-D" + define])

            swift_inputs = list(swift_srcs) + swift_response_inputs
            if bridging_header:
                swift_inputs.append(_apple_external_input(ctx, _package_relative(ctx, bridging_header)))
            # The bridging header may #include other headers, so feed
            # each exported header through as an action input too.
            for h in own_exported_headers:
                if h not in swift_inputs:
                    swift_inputs.append(h)
            for h in own_private_header_files + (project_header_inputs if swift_quote_map else []):
                if h not in swift_inputs:
                    swift_inputs.append(h)
            if compile_modulemap_path:
                swift_inputs.append(compile_modulemap_path)
            for mmap in auxiliary_modulemaps:
                if mmap not in swift_inputs:
                    swift_inputs.append(mmap)
            for header in auxiliary_modulemap_headers:
                if header not in swift_inputs:
                    swift_inputs.append(header)
            for header in authored_modulemap_headers:
                if header not in swift_inputs:
                    swift_inputs.append(header)
            for module_input in dep_modulemaps + dep_hmaps:
                if module_input not in swift_inputs:
                    swift_inputs.append(module_input)
            if hmap_path:
                swift_inputs.append(hmap_path)
            for header in staged_headers:
                swift_inputs.append(header)
            for plugin_input in _apple_swift_plugin_inputs(plugin_dylibs, plugin_executables):
                if plugin_input not in swift_inputs:
                    swift_inputs.append(plugin_input)
            for swiftmodule_input in _apple_swiftmodule_inputs_for_arch(compile_swiftmodule_inputs, arch):
                if swiftmodule_input not in swift_inputs:
                    swift_inputs.append(swiftmodule_input)
            for file in compile_framework_files:
                if file not in swift_inputs and file not in compile_framework_binaries:
                    swift_inputs.append(file)
            for overlay in compile_vfs_overlays:
                if overlay not in swift_inputs:
                    swift_inputs.append(overlay)

            swift_object_relative_dir = "Objects/" + module_name + arch_suffix
            swift_object_dir = ctx["build_dir"] + "/" + swift_object_relative_dir
            swift_object_map = {}
            swift_objects = []
            swift_output_file_map = ""
            if _apple_swift_emits_single_object(swift_flags):
                swift_objects.append(declare_output(module_name + arch_suffix + ".o"))
            else:
                for source_index in range(len(swift_srcs)):
                    src = swift_srcs[source_index]
                    object_name = str(source_index) + "-" + _apple_swift_module_name(src.replace("/", "_")) + ".o"
                    obj = declare_output(swift_object_relative_dir + "/" + object_name)
                    swift_objects.append(obj)
                    swift_object_map[src] = {"object": obj}
                swift_output_file_map = declare_output(module_name + arch_suffix + "-output-file-map.json")
                write_path(swift_output_file_map, _json_encode(swift_object_map))

            interop_flags = [] if swift_only else [
                "-parse-as-library",
                "-Xfrontend",
                "-emit-clang-header-min-access",
                "-Xfrontend",
                "internal",
            ]
            shared_compile = swift_base_argv + (_apple_swift_without_batch_mode(swift_flags) if split_swift_module else swift_flags) + interop_flags
            swift_compile_argv = shared_compile + (["-enable-batch-mode"] if split_swift_module else []) + ["-c"]
            module_output_flags = [
                "-emit-module",
                "-emit-module-path",
                swiftmodule,
                "-emit-objc-header",
                "-emit-objc-header-path",
                swift_objc_header,
            ]
            if not split_swift_module:
                swift_compile_argv.extend(module_output_flags)
            if swift_output_file_map:
                swift_compile_argv.extend(["-output-file-map", swift_output_file_map])
            else:
                swift_compile_argv.extend(["-o", swift_objects[0]])
            for src in swift_srcs:
                swift_compile_argv.append(src)
            swift_compile_inputs = list(swift_inputs) + ([swift_output_file_map] if swift_output_file_map else [])
            swift_module_outputs = [swiftmodule, swiftdoc, swift_objc_header] + swift_module_sidecars
            obsolete_modulemaps = [
                ctx["build_dir"] + "/module.modulemap",
                ctx["build_dir"] + "/swift.modulemap",
                ctx["build_dir"] + "/underlying.modulemap",
            ] if generated_framework_module else []

            memory_mib = 4096
            if "SWIFT_PACKAGE" in defines and _apple_swift_needs_batch_map(swift_flags):
                # Reserve driver headroom plus a frontend per job. Keep the full
                # allowance for large modules even when the package requests -j1.
                batches = max(_apple_swift_driver_jobs(swift_compile_argv), _apple_swift_package_jobs(len(swift_srcs)))
                memory_mib = min(memory_mib, 512 * (1 + batches))
            swift_action_attrs = {
                "resources": {"memory_bytes": memory_mib * 1024 * 1024},
                "depends_on_prior_actions": False,
                "env": swiftc["env"],
                "toolchain_identity": swiftc["identity"],
                "source_files": _action_source_files(swift_srcs),
                "presentation": _apple_action_metadata(triple, platform, sdk_variant, arch),
            }
            if authored_modulemap:
                swift_action_attrs["sandbox"] = "off"
            _apple_swift_action(ctx, attrs, swiftc, deps,
                incremental = _apple_incremental_objects(swift_srcs, swift_objects, swift_flags) if split_swift_module and swift_only else None,
                argv = swift_compile_argv,
                inputs = swift_compile_inputs,
                outputs = swift_objects if split_swift_module else swift_module_outputs + swift_objects,
                clean_paths = obsolete_modulemaps,
                create_dirs = [swift_object_dir],
                identifier = "swift_module_compile_" + module_name + arch_suffix,
                display_name = ("Compile Swift objects · " if split_swift_module else "Compile Swift module · ") + module_name + arch_suffix,
                **swift_action_attrs
            )
            if split_swift_module:
                _apple_swift_action(ctx, attrs, swiftc, deps,
                    argv = shared_compile + _apple_swift_module_only_flags() + module_output_flags + swift_srcs,
                    inputs = swift_inputs,
                    outputs = swift_module_outputs,
                    identifier = "swift_module_emit_" + module_name + arch_suffix,
                    display_name = "Emit Swift module · " + module_name + arch_suffix,
                    **swift_action_attrs
                )

            swift_libtool = _resolve_libtool(platform, sdk_variant, xcode_developer_dir)
            run_action(
                display_name = "Archive Swift library · " + ctx["label"]["name"],
                resources = {"memory_bytes": 512 * 1024 * 1024},
                presentation = _apple_action_metadata(triple, platform, sdk_variant, arch),
                source_files = _action_source_files(list(swift_objects)),
                argv = list(swift_libtool["argv"]) + ["-static", "-o", swift_archive] + swift_objects,
                inputs = list(swift_objects) + _apple_sdk_inputs(),
                outputs = [swift_archive],
                depends_on_prior_actions = not split_swift_module,
                env = swift_libtool["env"], requires_toolchain = _apple_requires(swift_libtool),
                toolchain_identity = swift_libtool["identity"],
                identifier = "libtool_swift_archive_" + module_name + arch_suffix,
            )

        arch_clang_objects = []
        if len(objc_srcs) > 0 or len(c_srcs) > 0 or len(cxx_srcs) > 0 or len(assembly_srcs) > 0:
            clang = _resolve_clang(platform, sdk_variant, xcode_developer_dir)

            def compile_with_clang(src, language):
                is_assembly = language == "assembler-with-cpp"
                # Sanitise the source path into a stable .o filename
                # under the build dir: `apps/ios/AppCore/Sources/A.m`
                # → `apps_ios_AppCore_Sources_A.m.o` (with `-<arch>`
                # appended for universal builds).
                sanitised = src.replace("/", "_")
                obj = declare_output(sanitised + arch_suffix + ".o")
                argv = [
                    clang["clang_path"] if language != "c++" else clang["clangxx_path"],
                    "-c",
                    "-x",
                    language,
                    "-arch",
                    arch,
                    "-isysroot",
                    clang["sdk_path"],
                    "-target",
                    triple,
                    "-o",
                    obj,
                ] + _apple_clang_debug_prefix_flags()
                if language == "objective-c" or language == "objective-c++":
                    argv.append("-fobjc-arc")
                if emit_dsym:
                    argv.append("-g")
                if enable_modules and not is_assembly:
                    argv.append("-fmodules")
                    argv.append("-fmodule-name=" + module_name)
                if not is_assembly:
                    for framework in sdk_frameworks:
                        argv.extend(["-framework", framework])
                argv.extend(_apple_header_search_flags(
                    compile_header_dirs + own_exported_header_dirs + own_private_header_dirs,
                    ([hmap_path] if hmap_path else []) + dep_hmaps,
                    quote_map = project_quote_map,
                ))
                for framework_dir in compile_framework_search_dirs:
                    argv.extend(["-F", framework_dir])
                if modulemap_path and not is_assembly:
                    argv.append("-fmodule-map-file=" + modulemap_path)
                if not is_assembly:
                    for mmap in auxiliary_modulemaps:
                        argv.append("-fmodule-map-file=" + mmap)
                    for mmap in dep_modulemaps:
                        argv.append("-fmodule-map-file=" + mmap)
                for overlay in compile_vfs_overlays:
                    argv.extend(["-ivfsoverlay", overlay])
                if prefix_header and not is_assembly:
                    argv.extend(["-include", _apple_external_input(ctx, _package_relative(ctx, prefix_header))])
                for define in clang_defines:
                    argv.append("-D" + define)
                argv.extend(xcode_warning_flags.get(language, []))
                for flag in clang_flags:
                    if is_assembly and flag.startswith("-std="):
                        continue
                    if language not in ["c++", "objective-c++"] and flag.startswith("-std=c++"):
                        continue
                    argv.append(flag)
                for flag in json_decode(per_source_clang_flags.get(src) or "[]"):
                    if is_assembly and flag.startswith("-std="):
                        continue
                    if language not in ["c++", "objective-c++"] and flag.startswith("-std=c++"):
                        continue
                    argv.append(flag)
                if "-fcoverage-mapping" in argv:
                    argv.append("-fcoverage-compilation-dir=.")
                argv.append(src)
                inputs = [src]
                for h in own_exported_headers:
                    if h not in inputs:
                        inputs.append(h)
                for h in own_private_header_files + project_header_inputs:
                    if h not in inputs:
                        inputs.append(h)
                if modulemap_path:
                    inputs.append(modulemap_path)
                for mmap in auxiliary_modulemaps:
                    if mmap not in inputs:
                        inputs.append(mmap)
                for header in auxiliary_modulemap_headers:
                    if header not in inputs:
                        inputs.append(header)
                for header in authored_modulemap_headers:
                    if header not in inputs:
                        inputs.append(header)
                for module_input in dep_modulemaps + dep_hmaps:
                    if module_input not in inputs:
                        inputs.append(module_input)
                if hmap_path:
                    inputs.append(hmap_path)
                for header in staged_headers:
                    inputs.append(header)
                if swift_objc_header:
                    inputs.append(swift_objc_header)
                if prefix_header and not is_assembly:
                    inputs.append(_apple_external_input(ctx, _package_relative(ctx, prefix_header)))
                for file in clang_framework_files:
                    if file not in inputs:
                        inputs.append(file)
                for overlay in compile_vfs_overlays:
                    if overlay not in inputs:
                        inputs.append(overlay)
                if authored_modulemap:
                    run_action(
                        display_name = "Compile " + src + arch_suffix,
                        cacheable = not attrs.get("_untracked_header_links"),
                        resources = {"memory_bytes": 1024 * 1024 * 1024},
                        source_files = _action_source_files([src]),
                        argv = argv,
                        inputs = inputs + _apple_sdk_inputs(),
                        outputs = [obj],
                        depends_on_prior_actions = False,
                        env = clang["env"], requires_toolchain = _apple_requires(clang),
                        sandbox = "off",
                        toolchain_identity = clang["identity"],
                        identifier = "clang_compile_" + module_name + arch_suffix + "_" + sanitised,
                    )
                else:
                    run_action(
                        display_name = "Compile " + src + arch_suffix,
                        cacheable = not attrs.get("_untracked_header_links"),
                        resources = {"memory_bytes": 1024 * 1024 * 1024},
                        source_files = _action_source_files([src]),
                        argv = argv,
                        inputs = inputs + _apple_sdk_inputs(),
                        outputs = [obj],
                        depends_on_prior_actions = False,
                        env = clang["env"], requires_toolchain = _apple_requires(clang),
                        toolchain_identity = clang["identity"],
                        identifier = "clang_compile_" + module_name + arch_suffix + "_" + sanitised,
                    )
                arch_clang_objects.append(obj)

            for src in objc_srcs:
                compile_with_clang(src, _apple_clang_language(attrs, src, "objective-c++" if src.endswith(".mm") else "objective-c"))
            for src in c_srcs:
                compile_with_clang(src, _apple_clang_language(attrs, src, "c"))
            for src in cxx_srcs:
                compile_with_clang(src, _apple_clang_language(attrs, src, "c++"))
            for src in assembly_srcs:
                compile_with_clang(src, "assembler-with-cpp")

        # Libtool merge into per_arch_archive. Only needed when there
        # is at least one non-Swift input alongside Swift; Swift-only
        # and C-only libraries already wrote into per_arch_archive.
        if not swift_only and len(swift_srcs) > 0:
            libtool = _resolve_libtool(platform, sdk_variant, xcode_developer_dir)
            libtool_argv = list(libtool["argv"]) + [
                "-static",
                "-o",
                per_arch_archive,
                swift_archive,
            ]
            libtool_argv.extend(arch_clang_objects)
            libtool_inputs = [swift_archive]
            libtool_inputs.extend(arch_clang_objects)
            run_action(
                display_name = "Merge static libraries · " + ctx["label"]["name"],
                resources = {"memory_bytes": 512 * 1024 * 1024},
                presentation = _apple_action_metadata(triple, platform, sdk_variant, arch),
                source_files = _action_source_files(libtool_inputs),
                argv = libtool_argv,
                inputs = libtool_inputs + _apple_sdk_inputs(),
                outputs = [per_arch_archive],
                env = libtool["env"], requires_toolchain = _apple_requires(libtool),
                toolchain_identity = libtool["identity"],
                identifier = "libtool_merge_" + module_name + arch_suffix,
            )
        elif len(swift_srcs) == 0 and len(arch_clang_objects) > 0:
            libtool = _resolve_libtool(platform, sdk_variant, xcode_developer_dir)
            libtool_argv = list(libtool["argv"]) + ["-static", "-o", per_arch_archive]
            libtool_argv.extend(arch_clang_objects)
            run_action(
                display_name = "Archive static library · " + ctx["label"]["name"],
                resources = {"memory_bytes": 512 * 1024 * 1024},
                presentation = _apple_action_metadata(triple, platform, sdk_variant, arch),
                source_files = _action_source_files(list(arch_clang_objects)),
                argv = libtool_argv,
                inputs = list(arch_clang_objects) + _apple_sdk_inputs(),
                outputs = [per_arch_archive],
                env = libtool["env"], requires_toolchain = _apple_requires(libtool),
                toolchain_identity = libtool["identity"],
                identifier = "libtool_archive_" + module_name + arch_suffix,
            )

        return per_arch_archive

    for arch in archs if has_sources else []:
        per_arch_archives.append(_compile_for_arch(arch))

    transitive_swiftmodule_inputs = _collect_transitive(
        exported_deps_records,
        "transitive_swiftmodule_inputs",
        swiftmodule_outputs,
    )

    # --- lipo merge --------------------------------------------------
    # For universal builds, combine the per-arch archives into the
    # final fat archive. Single-arch builds skip this entirely; the
    # one per-arch archive already wrote into `archive` directly.
    if is_universal and has_sources:
        lipo = _resolve_lipo(platform, sdk_variant, xcode_developer_dir)
        lipo_argv = list(lipo["argv"]) + ["-create", "-output", archive]
        lipo_argv.extend(per_arch_archives)
        run_action(
            display_name = "Combine architecture slices · " + ctx["label"]["name"],
            resources = {"memory_bytes": 512 * 1024 * 1024},
            presentation = _action_metadata(platforms = [_apple_action_metadata(_apple_triple(platform, target_sdk_version, sdk_variant, arch, mac_catalyst), platform, sdk_variant, arch)["platforms"][0] for arch in archs]),
            source_files = _action_source_files(list(per_arch_archives)),
            argv = lipo_argv,
            inputs = list(per_arch_archives) + _apple_sdk_inputs(),
            outputs = [archive],
            env = lipo["env"], requires_toolchain = _apple_requires(lipo),
            toolchain_identity = lipo["identity"],
            identifier = "lipo_" + module_name,
        )

    swift_objc_header = swift_objc_header_holder[0]
    own_framework_search_dirs = [_parent_dir(generated_framework_root)] if generated_framework_module else []
    own_framework_files = []
    if generated_framework_module:
        own_framework_files.append(modulemap_path)
        own_framework_files.append(generated_framework_overlay)
        for header in staged_headers:
            if header.startswith(generated_framework_root + "/"):
                own_framework_files.append(header)
        if swift_objc_header:
            own_framework_files.append(swift_objc_header)
    transitive_framework_search_dirs = _collect_transitive(
        exported_deps_records,
        "transitive_framework_search_dirs",
        own_framework_search_dirs,
    )
    transitive_framework_files = _collect_transitive(
        exported_deps_records,
        "transitive_framework_files",
        own_framework_files,
    )
    transitive_vfs_overlays = _collect_transitive(
        exported_deps_records,
        "transitive_vfs_overlays",
        [generated_framework_overlay] if generated_framework_overlay else [],
    )
    transitive_generated_headers = _collect_transitive(
        exported_deps_records,
        "transitive_generated_headers",
        ([swift_objc_header] if swift_objc_header else []) + auxiliary_modulemap_headers,
    )
    own_resource_bundles = []
    prepackage_outputs = _apple_run_prepackage_actions(ctx, attrs, own_archives)
    if resource_bundle_name:
        own_resource_bundles.append(_apple_create_resource_bundle(
            ctx,
            resources,
            structured_resources,
            resource_bundle_name,
            resource_bundle_id or ("dev.struo." + module_name + ".resources"),
            platform,
            minimum_os,
            xcode_developer_dir,
            module_name,
            _apple_resource_script_outputs(ctx, attrs) if platform == "watchos" else [],
        ))
    transitive_resource_bundles = _apple_collect_resource_bundles(deps, own_resource_bundles)

    _apple_run_postbuild_actions(ctx, attrs, _unique(own_archives + prepackage_outputs))

    public_modulemap = (swift_submodulemap if swift_submodule_replaces_modulemap else modulemap_path) or swift_interop_modulemap
    xcode_clang_interface = None
    if attrs.get("_xcode_provides_product_modulemap") and public_modulemap:
        xcode_clang_interface = {
            "modulemap": public_modulemap,
            "files": own_framework_files if generated_framework_module else _unique([public_modulemap] + own_exported_headers + authored_modulemap_headers + ([swift_objc_header] if swift_objc_header else [])),
            "search_dirs": own_framework_search_dirs,
            "overlays": [generated_framework_overlay] if generated_framework_overlay else [],
        }

    return {
        "label_id": ctx["label"]["id"],
        "swiftmodule_dir": ctx["build_dir"] if len(swift_srcs) > 0 else "",
        "module_name": module_name,
        "swift_testing": swift_testing,
        "xctest_support": xctest_support,
        "archive": archive,
        "objc_header": swift_objc_header,
        "alwayslink": alwayslink,
        "exported_headers": own_exported_headers,
        "exported_header_dirs": own_exported_header_dirs,
        "modulemap": public_modulemap,
        "_xcode_clang_interface": xcode_clang_interface,
        "hmap": hmap_path,
        "transitive_swiftmodule_dirs": transitive_swiftmodule_dirs,
        "transitive_swiftmodule_inputs": transitive_swiftmodule_inputs,
        "_exports_swift_modules": bool(swiftmodule_outputs) or _apple_exports_swift_modules(exported_deps_records),
        "transitive_exported_headers": transitive_exported_headers,
        "transitive_generated_headers": transitive_generated_headers,
        "transitive_framework_search_dirs": transitive_framework_search_dirs,
        "transitive_framework_files": transitive_framework_files,
        "transitive_vfs_overlays": transitive_vfs_overlays,
        "transitive_exported_header_dirs": transitive_exported_header_dirs,
        "transitive_modulemaps": transitive_modulemaps,
        "transitive_hmaps": transitive_hmaps,
        "transitive_archives": transitive_archives,
        "transitive_alwayslink_archives": transitive_alwayslink_archives,
        "transitive_sdk_frameworks": transitive_sdk_frameworks,
        "transitive_weak_sdk_frameworks": transitive_weak_sdk_frameworks,
        "transitive_sdk_dylibs": transitive_sdk_dylibs,
        "transitive_linkopts": transitive_linkopts,
        "transitive_plugin_dylibs": transitive_plugin_dylibs,
        "transitive_plugin_executables": transitive_plugin_executables,
        "transitive_plugin_resource_inputs": _collect_transitive(deps, "transitive_plugin_resource_inputs", []),
        "transitive_defines": transitive_defines,
        "transitive_link_framework_bundles": transitive_link_framework_bundles,
        "transitive_framework_bundles": transitive_framework_bundles,
        "transitive_frameworks": _apple_framework_bundle_paths(transitive_framework_bundles),
        "transitive_resource_bundles": transitive_resource_bundles,
    }

def _apple_system_module_impl(ctx):
    attrs = _resolve_attrs(ctx, ctx["attr"], ctx["label"]["id"], ["modulemap"])
    modulemap = _package_relative(ctx, attrs["modulemap"])
    headers = [_package_relative(ctx, header) for header in (attrs.get("headers") or [])]
    header_dirs = [_parent_dir(modulemap)]
    for directory in attrs.get("header_dirs") or []:
        directory = _package_relative(ctx, directory)
        if directory and directory not in header_dirs:
            header_dirs.append(directory)
    return {
        "label_id": ctx["label"]["id"],
        "module_name": _apple_xcframework_module_name([modulemap], ctx["label"]["name"]),
        "swiftmodule_dir": "",
        "archive": "",
        "objc_header": "",
        "alwayslink": False,
        "exported_headers": headers,
        "exported_header_dirs": header_dirs,
        "modulemap": modulemap,
        "hmap": "",
        "transitive_swiftmodule_dirs": [],
        "transitive_swiftmodule_inputs": [],
        "transitive_exported_headers": headers,
        "transitive_generated_headers": [],
        "transitive_framework_search_dirs": [],
        "transitive_framework_files": [],
        "transitive_vfs_overlays": [],
        "transitive_exported_header_dirs": header_dirs,
        "transitive_modulemaps": [modulemap],
        "transitive_hmaps": [],
        "transitive_archives": [],
        "transitive_alwayslink_archives": [],
        "transitive_sdk_frameworks": [],
        "transitive_weak_sdk_frameworks": [],
        "transitive_sdk_dylibs": attrs.get("sdk_dylibs") or [],
        "transitive_linkopts": attrs.get("linkopts") or [],
        "transitive_plugin_dylibs": [],
        "transitive_plugin_executables": [],
        "transitive_defines": [],
        "transitive_link_framework_bundles": [],
        "transitive_framework_bundles": [],
        "transitive_frameworks": [],
        "transitive_resource_bundles": [],
    }

_APPLE_PROFILE_RUNTIME_SUFFIXES = {
    "ios": ("ios", "iossim"),
    "macos": ("osx", "osx"),
    "tvos": ("tvos", "tvossim"),
    "watchos": ("watchos", "watchossim"),
    "visionos": ("xros", "xrossim"),
    "xros": ("xros", "xrossim"),
}

def _apple_clang_profile_runtime(platform, sdk_variant, xcode_developer_dir):
    # Vendor archives sometimes ship profile-instrumented objects whose strong
    # `___llvm_profile_runtime` reference the compiler driver only satisfies
    # under instrumentation flags. Appending the toolchain's profile runtime
    # as a lazy archive keeps such members linkable and is inert otherwise:
    # no runtime member is loaded unless an instrumented object was already
    # pulled into the link.
    suffixes = _APPLE_PROFILE_RUNTIME_SUFFIXES.get(platform)
    if not suffixes:
        return ""
    device_suffix, simulator_suffix = suffixes
    suffix = simulator_suffix if sdk_variant == "simulator" and platform != "macos" else device_suffix
    if _apple_execution_toolchain():
        sdk = _apple_worker_sdk(platform, sdk_variant, xcode_developer_dir)
        path = (sdk.get("profile_runtimes") or {}).get(suffix)
        return _apple_worker_path(path, "profile_runtimes." + suffix) if path else ""
    if _apple_xcode_facts():
        # The facts do not name the versioned clang resource directory, so
        # links leave the inert runtime out, as with a mocked toolchain.
        return ""
    if host_os() == "linux":
        sdk = _apple_linux_sdk(platform, sdk_variant, xcode_developer_dir)
        path = sdk["resource_dir"] + "/clang/lib/darwin/libclang_rt.profile_" + suffix + ".a"
        return path if host_file_exists(path) else ""
    env = {"DEVELOPER_DIR": xcode_developer_dir} if xcode_developer_dir else {}
    # Resolved fail-soft: a hermetic or mocked toolchain without these lookup
    # commands simply links without the runtime, as before.
    swallow = "\"$@\" 2>/dev/null; exit 0"
    sh = host_which("sh")
    clang = host_command([sh, "-c", swallow, "clang-lookup", host_which("xcrun"), "--find", "clang"], env = env).strip()
    if not clang:
        return ""
    resource_dir = host_command([sh, "-c", swallow, "clang-resource-dir", clang, "-print-resource-dir"], env = env).strip()
    if not resource_dir:
        return ""
    path = resource_dir + "/lib/darwin/libclang_rt.profile_" + suffix + ".a"
    return path if host_path_exists(path) else ""

def _apple_xcframework_platform(platform):
    if platform == "macos" or platform == "macosx":
        return "macos"
    if platform == "visionos" or platform == "xros":
        return "xros"
    return platform

# A property list file on this host, decoded without Xcode. Binary property
# lists are not text, so only a host with `plutil` reads them.
def _apple_plist_file(path):
    text = host_file_read(path, capture_errors = True)["value"]
    if text != None and not text.startswith("bplist"):
        return plist_decode(text, format = "openstep" if not text.lstrip().startswith("<") else "xml")
    plutil = host_which_optional("plutil")
    if not plutil:
        fail("`%s` is a binary property list, which only a host with `plutil` reads; convert it to XML with `plutil -convert xml1`" % path)
    return json_decode(host_command([plutil, "-convert", "json", "-o", "-", path]))

def _apple_xcframework_select_library(data, platform, sdk_variant, arch):
    wanted_platform = _apple_xcframework_platform(platform)
    wanted_variant = "simulator" if sdk_variant == "simulator" and wanted_platform != "macos" else ""
    for library in data.get("AvailableLibraries") or []:
        if library.get("SupportedPlatform") == wanted_platform and (library.get("SupportedPlatformVariant") or "") == wanted_variant and arch in (library.get("SupportedArchitectures") or []):
            return library
    return None

def _apple_xcframework_module_name(modulemaps, fallback):
    for modulemap in modulemaps:
        for raw_line in host_file_read(_apple_workspace_absolute(modulemap)).split("\n"):
            parts = raw_line.strip().replace("{", " ").split()
            if len(parts) >= 2 and parts[0] == "module":
                return parts[1]
            if len(parts) >= 3 and parts[0] == "framework" and parts[1] == "module":
                return parts[2]
            if len(parts) >= 3 and parts[0] == "explicit" and parts[1] == "module":
                return parts[2]
    return fallback

def _apple_xcframework_static_library_name(path):
    name = _basename(path)
    if name.endswith(".a"):
        name = name[:len(name) - 2]
    if name.startswith("lib"):
        name = name[3:]
    return name

def _apple_xcframework_archive_modulemaps(files, headers_dir):
    modulemaps = [path for path in files if path.endswith(".modulemap")]
    return ([path for path in modulemaps if path.startswith(headers_dir + "/")] if headers_dir else []) or modulemaps

def _apple_prebuilt_library_provider(ctx, deps, library, module_name, files, header_dirs, modulemaps, archives):
    transitive_framework_bundles = _apple_collect_runtime_framework_bundles(deps)
    modules = [path for path in files if path.endswith(".swiftmodule")]
    return {
        "label_id": ctx["label"]["id"],
        "framework_path": library,
        "framework_module_name": module_name,
        "framework_files": files,
        "transitive_swiftmodule_dirs": _collect_transitive(deps, "transitive_swiftmodule_dirs", []),
        "transitive_swiftmodule_inputs": _collect_transitive(deps, "transitive_swiftmodule_inputs", modules),
        "_exports_swift_modules": bool(modules) or _apple_exports_swift_modules(deps),
        "transitive_exported_header_dirs": _collect_transitive(deps, "transitive_exported_header_dirs", header_dirs),
        "transitive_modulemaps": _collect_transitive(deps, "transitive_modulemaps", modulemaps),
        "transitive_archives": archives,
        "transitive_framework_search_dirs": _collect_transitive(deps, "transitive_framework_search_dirs", []),
        "transitive_framework_files": _collect_transitive(deps, "transitive_framework_files", files),
        "transitive_link_framework_bundles": _apple_collect_link_framework_bundles(deps),
        "transitive_framework_bundles": transitive_framework_bundles,
        "transitive_frameworks": _apple_framework_bundle_paths(transitive_framework_bundles),
        "transitive_sdk_frameworks": [],
        "transitive_weak_sdk_frameworks": [],
        "transitive_sdk_dylibs": [],
        "transitive_linkopts": [],
    }

# Swift Package Manager matches artifact bundle variants on architecture,
# vendor, operating system, and environment, ignoring OS versions.
def _apple_artifact_bundle_triple(triple):
    parts = triple.split("-")
    if len(parts) < 3:
        return triple
    arch = "arm64" if parts[0] == "aarch64" else parts[0]
    os = parts[2].rstrip("0123456789.")
    if os == "macos":
        os = "macosx"
    return "-".join([arch, parts[1], os] + parts[3:])

def _apple_artifact_bundle_import_impl(ctx):
    attrs = _resolve_attrs(ctx, ctx["attr"], ctx["label"]["id"], ["bundle"])
    label = ctx["label"]["id"]
    bundle = attrs.get("bundle") or ""
    platform = attrs.get("platform") or ""
    sdk_variant = attrs.get("sdk_variant") or "simulator"
    if not bundle or not platform:
        fail(label + ": bundle and platform are required")
    root = workspace_root() + "/"
    if not host_file_exists(root + bundle + "/info.json"):
        # A downloaded archive extracts to a directory that contains the bundle.
        candidates = [path for path in host_command([host_which("find"), "-L", root + bundle, "-mindepth", "1", "-maxdepth", "1", "-type", "d", "-name", "*.artifactbundle"]).split("\n") if path]
        if len(candidates) != 1:
            fail(label + ": expected one `.artifactbundle` with info.json in `" + bundle + "`, found " + str(len(candidates)))
        bundle = candidates[0][len(root):]
    info = json_decode(host_file_read(root + bundle + "/info.json"))
    artifacts = info.get("artifacts") or {}
    names = [name for name in sorted(artifacts.keys()) if (artifacts[name].get("type") or "") == "staticLibrary"]
    if not names:
        fail(label + ": artifact bundle `" + bundle + "` has no staticLibrary artifact; only static library artifact bundles can be linked")
    name = ctx["label"]["name"] if ctx["label"]["name"] in names else names[0]
    arch = attrs.get("arch") or _apple_default_arch(platform, sdk_variant)
    wanted = _apple_artifact_bundle_triple(_apple_triple(platform, "", sdk_variant, arch, False))
    selected = None
    offered = []
    for variant in artifacts[name].get("variants") or []:
        triples = variant.get("supportedTriples") or []
        offered.extend(triples)
        if selected == None and wanted in [_apple_artifact_bundle_triple(triple) for triple in triples]:
            selected = variant
    if selected == None:
        fail(label + ": artifact bundle `" + bundle + "` has no variant for " + wanted + "; it supports " + ", ".join(sorted(offered)))
    library = bundle + "/" + selected["path"]
    if not host_file_exists(root + library):
        fail(label + ": artifact bundle `" + bundle + "` is missing `" + selected["path"] + "`")
    metadata = selected.get("staticLibraryMetadata") or {}
    header_dirs = [bundle + "/" + path for path in metadata.get("headerPaths") or []]
    modulemaps = [bundle + "/" + metadata["moduleMapPath"]] if metadata.get("moduleMapPath") else []
    files = [library]
    for directory in header_dirs:
        files.extend([path[len(root):] for path in host_command([host_which("find"), "-L", root + directory, "-type", "f"]).split("\n") if path])
    if not modulemaps:
        modulemaps = [path for path in files if _basename(path) == "module.modulemap"]
    files = _unique(files + modulemaps)
    module_name = attrs.get("module_name") or _apple_xcframework_module_name(modulemaps, name)
    return _apple_prebuilt_library_provider(ctx, _apple_native_deps(ctx), library, module_name, files, header_dirs, modulemaps, [library])

def _apple_xcframework_files(path):
    return [_apple_workspace_relative(file) for file in host_command([host_which("find"), "-L", _apple_workspace_absolute(path), "-type", "f"]).split("\n") if file]

def _apple_xcframework_import_impl(ctx):
    attrs = _resolve_attrs(ctx, ctx["attr"], ctx["label"]["id"], ["bundle"])
    bundle = attrs.get("bundle") or ""
    platform = attrs.get("platform") or ""
    sdk_variant = attrs.get("sdk_variant") or "simulator"
    if not bundle or not platform:
        fail(ctx["label"]["id"] + ": bundle and platform are required")
    if not bundle.lower().endswith(".xcframework") and not host_file_exists(workspace_root() + "/" + bundle + "/Info.plist"):
        root = workspace_root() + "/"
        candidates = [path for path in host_command([host_which("find"), root + bundle, "-mindepth", "1", "-type", "d", "-iname", "*.xcframework", "-prune"]).split("\n") if path and host_file_exists(path + "/Info.plist")]
        if len(candidates) != 1:
            fail(ctx["label"]["id"] + ": expected one XCFramework in `" + bundle + "`, found " + str(len(candidates)))
        bundle = candidates[0][len(root):]
    info = bundle + "/Info.plist"
    absolute_info = workspace_root() + "/" + info
    if not host_file_exists(absolute_info):
        fail(ctx["label"]["id"] + ": XCFramework bundle is missing Info.plist: `" + bundle + "`")
    data = _apple_plist_file(absolute_info)
    wanted_platform = _apple_xcframework_platform(platform)
    wanted_variant = "simulator" if sdk_variant == "simulator" and wanted_platform != "macos" else ""
    wanted_arch = attrs.get("arch") or _apple_default_arch(platform, sdk_variant)
    selected = _apple_xcframework_select_library(data, platform, sdk_variant, wanted_arch)
    if selected == None:
        fail(ctx["label"]["id"] + ": XCFramework `" + bundle + "` has no " + wanted_platform + " " + wanted_variant + " slice for " + wanted_arch)
    library_path = selected.get("LibraryPath") or selected.get("BinaryPath") or ""
    if not library_path:
        fail(ctx["label"]["id"] + ": selected XCFramework slice has no library path")
    for path in [selected["LibraryIdentifier"], library_path, selected.get("BinaryPath") or "", selected.get("HeadersPath") or ""]:
        if path.startswith("/") or ".." in path.split("/"):
            fail(ctx["label"]["id"] + ": XCFramework metadata path escapes `" + bundle + "`: " + path)
    slice_path = bundle + "/" + selected["LibraryIdentifier"]
    library = slice_path + "/" + library_path
    binary_path = selected.get("BinaryPath") or ""
    if not binary_path:
        binary_path = library_path + "/" + _basename(library_path).replace(".framework", "") if library_path.endswith(".framework") else library_path
    binary = slice_path + "/" + binary_path
    files = _apple_xcframework_files(slice_path)
    is_framework = library_path.endswith(".framework")
    expected_binary = binary if is_framework else library
    if not files or expected_binary not in files:
        fail(ctx["label"]["id"] + ": selected XCFramework slice is missing `" + library + "`")
    linkage = "static" if library_path.endswith(".a") or "current ar archive" in host_command([host_which("file"), workspace_root() + "/" + binary]) else "dynamic"
    deps = _apple_native_deps(ctx)
    # Dependency edges on an imported XCFramework are inferred (a prebuilt
    # Swift module requires other prebuilt modules to load). They make the
    # dependency's modules visible to consumers at compile time, including the
    # framework bundles that carry search directories and autolink
    # suppression, but they are not link edges: archives, SDK libraries, and
    # linker options stay own-only so the generated project's build phases
    # remain the only source of link inputs.
    if not is_framework:
        headers_path = selected.get("HeadersPath") or ""
        headers_dir = slice_path + "/" + headers_path if headers_path else ""
        modulemaps = _apple_xcframework_archive_modulemaps(files, headers_dir)
        module_name = attrs.get("module_name") or _apple_xcframework_module_name(modulemaps, _apple_xcframework_static_library_name(library_path))
        return _apple_prebuilt_library_provider(ctx, deps, library, module_name, files, [headers_dir] if headers_dir else [], modulemaps, [binary] if linkage == "static" else [])
    module_name = attrs.get("module_name") or _basename(library_path).replace(".framework", "")
    own_bundle = _apple_framework_bundle(library, module_name, files, ctx["label"]["id"])
    own_bundle["linkage"] = linkage
    own_bundle["xcframework"] = True
    transitive_framework_bundles = _apple_collect_runtime_framework_bundles(deps, [] if linkage == "static" else [own_bundle])
    modules = [path for path in files if path.endswith(".swiftmodule")]
    return {
        "label_id": ctx["label"]["id"],
        "framework_path": library,
        "framework_module_name": module_name,
        "framework_files": files,
        "transitive_swiftmodule_dirs": _collect_transitive(deps, "transitive_swiftmodule_dirs", []),
        "transitive_swiftmodule_inputs": _collect_transitive(deps, "transitive_swiftmodule_inputs", modules),
        "_exports_swift_modules": bool(modules) or _apple_exports_swift_modules(deps),
        "transitive_exported_header_dirs": _collect_transitive(deps, "transitive_exported_header_dirs", []),
        "transitive_modulemaps": _collect_transitive(deps, "transitive_modulemaps", []),
        "transitive_archives": [binary] if linkage == "static" else [],
        "transitive_framework_search_dirs": _collect_transitive(deps, "transitive_framework_search_dirs", []),
        "transitive_framework_files": _collect_transitive(deps, "transitive_framework_files", []),
        "transitive_link_framework_bundles": _apple_collect_link_framework_bundles(deps, [own_bundle]),
        "transitive_framework_bundles": transitive_framework_bundles,
        "transitive_frameworks": _apple_framework_bundle_paths(transitive_framework_bundles),
        "transitive_sdk_frameworks": [],
        "transitive_weak_sdk_frameworks": [],
        "transitive_sdk_dylibs": [],
        "transitive_linkopts": [],
    }

def _swift_macro_impl(ctx):
    if _apple_execution_os() == "linux":
        fail(ctx["label"]["id"] + ": swift_macro currently requires macOS; provide a Linux compiler plugin through binary_swift_plugins instead")
    attrs = _resolve_attrs(ctx, ctx["attr"], ctx["label"]["id"], ["module_name"])
    minimum_os = attrs.get("minimum_os") or "13.0"
    xcode_developer_dir = attrs.get("xcode_developer_dir") or ""
    module_name = attrs.get("module_name") or ctx["label"]["name"]
    swift_flags = attrs.get("swift_flags") or []

    all_srcs = _unique(glob(ctx["srcs"]) + _apple_declared_source_paths(ctx))
    swift_srcs = _filter_swift_sources(all_srcs)
    if len(swift_srcs) == 0:
        fail("swift_macro " + ctx["label"]["id"] + " has no Swift sources (.swift)")

    # Swift macros are host-loaded compiler plugins. They always build
    # for macOS in the simulator-equivalent SDK; macOS ignores the
    # variant anyway.
    swiftc = _resolve_swiftc("macos", "simulator", xcode_developer_dir)
    triple = _apple_triple("macos", minimum_os, "simulator", host_arch(), False)

    plugin_executable = declare_output(module_name + "-tool")
    plugin_swiftmodule = declare_output(module_name + ".swiftmodule")
    plugin_swiftdoc = declare_output(module_name + ".swiftdoc")
    plugin_module_sidecars = _apple_swift_module_sidecars(plugin_swiftmodule)

    deps = _apple_native_deps(ctx)
    _validate_apple_native_deps(deps, ctx["label"]["id"])
    (
        dep_swiftmodule_dirs,
        dep_header_dirs,
        dep_modulemaps,
        dep_hmaps,
        dep_archives,
        dep_framework_search_dirs,
        dep_framework_module_names,
        dep_framework_files,
        dep_sdk_frameworks,
        dep_sdk_dylibs,
        dep_linkopts,
        dep_vfs_overlays,
        plugin_dylibs,
        plugin_executables,
    ) = _collect_dep_compile_inputs(deps, ctx["build_dir"])
    dep_swiftmodule_inputs = _apple_collect_swiftmodule_inputs(deps)

    # The sources compile twice: once into the plugin executable the compiler
    # loads, and once into an archive a test target can link. Everything that
    # describes how to compile them is shared.
    compile_argv = []
    for d in dep_swiftmodule_dirs:
        compile_argv.extend(["-I", d])
    compile_argv.extend(_apple_header_search_flags(dep_header_dirs, dep_hmaps, swift = True))
    for modulemap in dep_modulemaps:
        compile_argv.extend(["-Xcc", "-fmodule-map-file=" + modulemap])
    for overlay in dep_vfs_overlays:
        compile_argv.extend(["-Xcc", "-ivfsoverlay", "-Xcc", overlay])
    for framework_dir in dep_framework_search_dirs:
        compile_argv.extend(["-F", framework_dir])
    _apple_disable_static_framework_autolinking(compile_argv, _apple_collect_link_framework_bundles(deps), deps)
    for framework in dep_framework_module_names:
        compile_argv.extend(["-framework", framework])
    for fw in dep_sdk_frameworks:
        compile_argv.extend(["-framework", fw])
    sdk_link_flags = ["-l" + dylib for dylib in dep_sdk_dylibs]
    compile_argv.extend(sdk_link_flags)
    _apple_add_swift_plugin_args(compile_argv, plugin_dylibs, plugin_executables)
    for flag in _apple_swift_link_flags(swift_flags):
        compile_argv.append(flag)

    swift_argv = list(swiftc["argv"]) + [
        "-emit-executable",
        "-emit-module",
        "-module-name",
        module_name,
        "-emit-module-path",
        plugin_swiftmodule,
        "-avoid-emit-module-source-info",
        "-target",
        triple,
        "-parse-as-library",
        "-o",
        plugin_executable,
    ] + compile_argv + _apple_reproducible_link_flags()
    for src in swift_srcs:
        swift_argv.append(src)
    # Dep archives appear as positional inputs; swiftc forwards
    # unknown-extension inputs to the linker.
    for ar in dep_archives:
        swift_argv.append(ar)
    for opt in dep_linkopts:
        swift_argv.append(opt)

    swift_inputs = list(swift_srcs)
    for ar in dep_archives:
        if ar not in swift_inputs:
            swift_inputs.append(ar)
    for modulemap in dep_modulemaps:
        if modulemap not in swift_inputs:
            swift_inputs.append(modulemap)
    for hmap in dep_hmaps:
        if hmap not in swift_inputs:
            swift_inputs.append(hmap)
    for swiftmodule_input in _apple_swiftmodule_inputs_for_arch(dep_swiftmodule_inputs, host_arch()):
        if swiftmodule_input not in swift_inputs:
            swift_inputs.append(swiftmodule_input)
    for file in dep_framework_files:
        if file not in swift_inputs:
            swift_inputs.append(file)
    for overlay in dep_vfs_overlays:
        if overlay not in swift_inputs:
            swift_inputs.append(overlay)
    for plugin_input in _apple_swift_plugin_inputs(plugin_dylibs, plugin_executables):
        if plugin_input not in swift_inputs:
            swift_inputs.append(plugin_input)
    for path in _apple_link_option_inputs(sdk_link_flags + dep_linkopts, swift_flags, driver_flags_first = True):
        if path not in swift_inputs:
            swift_inputs.append(path)

    _apple_swift_action(ctx, attrs, swiftc, ctx["deps"],
        argv = swift_argv,
        inputs = swift_inputs,
        outputs = [plugin_executable, plugin_swiftmodule, plugin_swiftdoc] + plugin_module_sidecars,
        resources = {"memory_bytes": 4 * 1024 * 1024 * 1024},
        env = swiftc["env"],
        toolchain_identity = swiftc["identity"],
        identifier = "swift_macro_compile_" + module_name,
        display_name = "Compile Swift macro · " + module_name,
        presentation = _apple_action_metadata(triple, "macos", "device", host_arch(), "build-tool"),
        source_files = _action_source_files(swift_inputs),
    )

    # A macro is a tool for the targets that expand it, so its code stays out
    # of what they link. A test target is the exception: it imports the module
    # to exercise the implementation types, which needs them as an archive.
    plugin_archive = declare_output(module_name + ".a")
    archive_argv = list(swiftc["argv"]) + [
        "-emit-library",
        "-static",
        "-module-name",
        module_name,
        "-target",
        triple,
        "-parse-as-library",
        "-o",
        plugin_archive,
    ] + compile_argv + swift_srcs
    _apple_swift_action(ctx, attrs, swiftc, ctx["deps"],
        argv = archive_argv,
        inputs = swift_inputs,
        outputs = [plugin_archive],
        resources = {"memory_bytes": 4 * 1024 * 1024 * 1024},
        env = swiftc["env"],
        toolchain_identity = swiftc["identity"],
        identifier = "swift_macro_archive_" + module_name,
        display_name = "Archive Swift macro · " + module_name,
        presentation = _apple_action_metadata(triple, "macos", "device", host_arch(), "build-tool"),
        source_files = _action_source_files(swift_inputs),
    )

    embedded_resources = {"files": []}
    if _apple_collect_resource_bundles(deps):
        embedded_resources = _apple_embed_resource_bundles(ctx, deps, "", _resolve_codesign(xcode_developer_dir), "swift_macro_embed_resource")
    return {
        "label_id": ctx["label"]["id"],
        "plugin_executable": plugin_executable,
        "module_name": module_name,
        "plugin_module_name": module_name,
        "transitive_plugin_executables": [plugin_executable + "#" + module_name],
        "transitive_plugin_resource_inputs": _collect_transitive(deps, "transitive_plugin_resource_inputs", embedded_resources["files"]),
        "transitive_plugin_resource_bundles": _apple_collect_resource_bundles(deps),
        "transitive_plugin_module_dirs": _unique([ctx["build_dir"]] + dep_swiftmodule_dirs),
        "transitive_plugin_modulemaps": list(dep_modulemaps),
        "transitive_plugin_header_dirs": list(dep_header_dirs),
        "transitive_plugin_framework_search_dirs": list(dep_framework_search_dirs),
        "transitive_plugin_framework_files": list(dep_framework_files),
        "transitive_plugin_non_clang_framework_files": list(_apple_non_clang_framework_files(deps)),
        "transitive_plugin_hmaps": list(dep_hmaps),
        "transitive_plugin_vfs_overlays": list(dep_vfs_overlays),
        "transitive_plugin_archives": _unique([plugin_archive] + dep_archives),
        "transitive_plugin_module_inputs": _unique(
            [plugin_swiftmodule] + plugin_module_sidecars +
            _apple_swiftmodule_inputs_for_arch(dep_swiftmodule_inputs, host_arch()),
        ),
    }

# --- Bundle helpers ----------------------------------------------------
#
# `_render_plist` emits a deterministic XML property list from a flat
# string-valued dict. Sufficient for the Info.plist payloads framework
# and application bundles need; richer types (arrays, bools) layer on
# through small per-key templates.

def _apple_plist_value_lines(value, indent):
    if type(value) == type(True):
        return [indent + ("<true/>" if value else "<false/>")]
    if type(value) == type(0):
        return [indent + "<integer>" + str(value) + "</integer>"]
    if type(value) == type([]):
        if not value:
            return [indent + "<array/>"]
        lines = [indent + "<array>"]
        for item in value:
            lines.extend(_apple_plist_value_lines(item, indent + "\t"))
        return lines + [indent + "</array>"]
    if type(value) == type({}):
        if not value:
            return [indent + "<dict/>"]
        lines = [indent + "<dict>"]
        for key in sorted(value.keys()):
            lines.append(indent + "\t<key>" + _xml_escape(key) + "</key>")
            lines.extend(_apple_plist_value_lines(value[key], indent + "\t"))
        return lines + [indent + "</dict>"]
    return [indent + "<string>" + _xml_escape(str(value)) + "</string>"]

# rules_apple's `families` values and their `UIDeviceFamily` codes; `mac`
# adds no code.
_APPLE_DEVICE_FAMILY_CODES = {"iphone": 1, "ipad": 2, "tv": 3, "watch": 4, "vision": 7, "mac": 0}
_APPLE_DEFAULT_FAMILY = {"tvos": "tv", "watchos": "watch", "visionos": "vision", "xros": "vision", "macos": "mac", "macosx": "mac"}

def _apple_plist_value_text(key, value, indent):
    return "\n".join([indent + "<key>" + _xml_escape(key) + "</key>"] + _apple_plist_value_lines(value, indent)) + "\n"

def _apple_plist_merge(contents, entries):
    # Merges `entries` into a property list the way swift-build merges
    # generated content: scalars replace, arrays append missing items, and
    # dictionaries merge one level deep.
    for key in sorted(entries.keys()):
        value = entries[key]
        entry = _apple_plist_entry(contents, key)
        if entry == None:
            closing = contents.rfind("</dict>")
            contents = contents[:closing] + _apple_plist_value_text(key, value, "\t") + contents[closing:]
            continue
        start, inner_start, inner_end, end = entry
        tag = contents[contents.rfind("<", 0, inner_start) + 1:inner_start - 1].split(" ")[0]
        if inner_start == end:
            tag = ""
        inner = contents[inner_start:inner_end]
        if type(value) == type([]) and tag == "array":
            existing = "".join(inner.split())
            additions = ["\n".join(_apple_plist_value_lines(item, "\t\t")) + "\n" for item in value]
            additions = [item for item in additions if "".join(item.split()) not in existing]
            contents = contents[:inner_end] + "".join(additions) + contents[inner_end:]
        elif type(value) == type({}) and tag == "dict":
            for child_key in sorted(value.keys()):
                child = _apple_plist_entry(inner, child_key)
                text = _apple_plist_value_text(child_key, value[child_key], "\t\t")
                inner = inner + text if child == None else inner[:child[0]] + text + inner[child[3]:]
            contents = contents[:inner_start] + inner + contents[inner_end:]
        else:
            contents = contents[:start] + _apple_plist_value_text(key, value, "\t").lstrip("\t").rstrip("\n") + contents[end:]
    return contents

def _render_plist(entries, bool_entries = {}, array_entries = {}, typed_entries = {}):
    lines = [
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>",
        "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">",
        "<plist version=\"1.0\">",
        "<dict>",
    ]
    for key in sorted(entries.keys()):
        lines.append("\t<key>" + key + "</key>")
        lines.append("\t<string>" + entries[key] + "</string>")
    for key in sorted(bool_entries.keys()):
        lines.append("\t<key>" + key + "</key>")
        lines.append("\t<true/>" if bool_entries[key] else "\t<false/>")
    for key in sorted(array_entries.keys()):
        lines.append("\t<key>" + key + "</key>")
        lines.append("\t<array>")
        for item in array_entries[key]:
            # The dict shape signals an integer (e.g. UIDeviceFamily); a
            # bare string is wrapped as a <string>.
            if type(item) == "dict" and "integer" in item:
                lines.append("\t\t<integer>" + str(item["integer"]) + "</integer>")
            else:
                lines.append("\t\t<string>" + str(item) + "</string>")
        lines.append("\t</array>")
    for key in sorted(typed_entries.keys()):
        lines.append("\t<key>" + _xml_escape(key) + "</key>")
        lines.extend(_apple_plist_value_lines(typed_entries[key], "\t"))
    lines.append("</dict>")
    lines.append("</plist>")
    lines.append("")
    return "\n".join(lines)

def _apple_plist_entry(contents, key):
    # Returns the start, value bounds and end of `key`'s entry, or None.
    start = contents.find("<key>" + key + "</key>")
    if start < 0:
        return None
    value_start = contents.find("<", start + len("<key>" + key + "</key>"))
    tag_end = contents.find(">", value_start)
    if value_start < 0 or tag_end < 0:
        return None
    if contents[tag_end - 1] == "/":
        return (start, value_start, tag_end + 1, tag_end + 1)
    tag = contents[value_start + 1:tag_end].split(" ")[0]
    closing = contents.find("</" + tag + ">", tag_end)
    if closing < 0:
        return None
    return (start, tag_end + 1, closing, closing + len("</" + tag + ">"))

_APPLE_FRAMEWORK_PRIVACY_MANIFESTS = ["PrivacyInfo.xcprivacy", "Resources/PrivacyInfo.xcprivacy", "Versions/A/Resources/PrivacyInfo.xcprivacy"]

def apple_info_plist_merge_plan(ctx):
    spec = ctx["args"]
    root = workspace_root() + "/"
    contents = host_file_read(root + spec["base"])
    partial = plist_decode(host_file_read(root + spec["partial"])) if spec.get("partial") else {}
    # Like Xcode, record the tracking domains of embedded frameworks' privacy
    # manifests in the application's own Info.plist.
    tracking_domains = []
    for manifest in spec.get("privacy_manifests") or []:
        tracking_domains.extend(_apple_plist_file(root + manifest).get("NSPrivacyTrackingDomains") or [])
    # Re-encoding is only needed when something contributes keys, so a bundle
    # without them keeps its Info.plist byte for byte.
    if partial or tracking_domains:
        merged = plist_decode(contents)
        merged.update(partial)
        if tracking_domains:
            merged["NSPrivacyTrackingDomains"] = sorted(_unique((merged.get("NSPrivacyTrackingDomains") or []) + tracking_domains))
        contents = plist_encode(merged)
    write_path(spec["output"], contents)

def _apple_version_less(left, right):
    left_parts = [int(part) if part.isdigit() else 0 for part in left.strip().split(".")]
    right_parts = [int(part) if part.isdigit() else 0 for part in right.strip().split(".")]
    width = max(len(left_parts), len(right_parts))
    left_parts = left_parts + [0] * (width - len(left_parts))
    right_parts = right_parts + [0] * (width - len(right_parts))
    return left_parts < right_parts

def _apple_plist_with_build_entries(contents, entries, array_entries, replace = []):
    # Mirrors Xcode's Info.plist processing for templates: build-derived keys
    # the template leaves out are added, keys in `replace` (UIDeviceFamily
    # from TARGETED_DEVICE_FAMILY) are overwritten, and a deployment target
    # key below the build's value is raised to it.
    updates = {}
    update_arrays = {}
    for key, value in entries.items():
        entry = _apple_plist_entry(contents, key)
        if entry == None or key in replace:
            updates[key] = value
        elif key in ["MinimumOSVersion", "LSMinimumSystemVersion"]:
            current = contents[entry[1]:entry[2]] if entry[1] != entry[2] else ""
            if not current.strip() or _apple_version_less(current, value):
                updates[key] = value
    for key, value in array_entries.items():
        if value and (key in replace or _apple_plist_entry(contents, key) == None):
            update_arrays[key] = value
    for key in list(updates.keys()) + list(update_arrays.keys()):
        entry = _apple_plist_entry(contents, key)
        if entry != None:
            contents = contents[:entry[0]] + contents[entry[3]:]
    if not updates and not update_arrays:
        return contents
    closing = contents.rfind("</dict>")
    if closing < 0:
        return contents
    rendered = _render_plist(updates, {}, update_arrays)
    body = rendered[rendered.find("<dict>\n") + len("<dict>\n"):rendered.rfind("</dict>")]
    return contents[:closing] + body + contents[closing:]

def _apple_version_file_value(path, key):
    if not host_file_exists(path):
        return ""
    contents = host_file_read(path)
    entry = _apple_plist_entry(contents, key)
    return contents[entry[1]:entry[2]].strip() if entry != None else ""

def _apple_xcode_build_plist_entries(sdk_path, sdk_name = ""):
    # The build environment keys Xcode writes into every product's Info.plist.
    # Each comes from the version file of the selected SDK, the Xcode that
    # contains it, or the build machine, and is omitted when that file is
    # absent, such as for an SDK outside Xcode. A remote worker's files are
    # not readable from the coordinator, so its builds omit them all.
    if _apple_execution_toolchain():
        return {}
    facts = _apple_xcode_facts()
    if facts:
        # The facts record the SDK and Xcode builds. The build machine's OS
        # is not part of them, so `BuildMachineOSBuild` is left out.
        sdk = _apple_facts_sdk(facts, sdk_name)[1]
        settings = sdk.get("settings") or {}
        entries = {
            "DTSDKName": settings.get("CanonicalName") or "",
            "DTPlatformVersion": settings.get("Version") or "",
            "DTSDKBuild": sdk.get("build") or "",
            "DTPlatformBuild": sdk.get("build") or "",
            "DTXcodeBuild": facts["record"]["build"],
            "DTCompiler": "com.apple.compilers.llvm.clang.1_0",
        }
        parts = (facts["record"]["version"].split(".") + ["0", "0"])[:3]
        entries["DTXcode"] = ("0" + parts[0])[-2:] + parts[1][:1] + parts[2][:1]
        return {key: value for key, value in entries.items() if value}
    entries = {}
    settings_path = sdk_path + "/SDKSettings.json"
    if host_file_exists(settings_path):
        settings = json_decode(host_file_read(settings_path))
        if settings.get("CanonicalName"):
            entries["DTSDKName"] = settings["CanonicalName"]
        if settings.get("Version"):
            entries["DTPlatformVersion"] = settings["Version"]
    sdk_build = _apple_version_file_value(sdk_path + "/System/Library/CoreServices/SystemVersion.plist", "ProductBuildVersion")
    if sdk_build:
        entries["DTSDKBuild"] = sdk_build
        entries["DTPlatformBuild"] = sdk_build
    developer = sdk_path.find("/Contents/Developer/")
    if developer >= 0:
        version_plist = sdk_path[:developer] + "/Contents/version.plist"
        xcode_version = _apple_version_file_value(version_plist, "CFBundleShortVersionString")
        if xcode_version:
            # Xcode 16.2 is "1620" and 9.4.1 is "0941".
            parts = (xcode_version.split(".") + ["0", "0"])[:3]
            entries["DTXcode"] = ("0" + parts[0])[-2:] + parts[1][:1] + parts[2][:1]
            entries["DTXcodeBuild"] = _apple_version_file_value(version_plist, "ProductBuildVersion")
            entries["DTCompiler"] = "com.apple.compilers.llvm.clang.1_0"
    machine_build = _apple_version_file_value("/System/Library/CoreServices/SystemVersion.plist", "ProductBuildVersion")
    if machine_build:
        entries["BuildMachineOSBuild"] = machine_build
    return {key: value for key, value in entries.items() if value}

def _apple_simulator_entitlements(contents, development_team, bundle_id):
    # Xcode gives every simulator app an application identifier. Without a
    # team, it signs for `FAKETEAMID` and leaves the team prefix empty.
    team_prefix = development_team + "." if development_team else ""
    prefix = team_prefix or "FAKETEAMID."
    for name, value in [("AppIdentifierPrefix", prefix), ("TeamIdentifierPrefix", team_prefix)]:
        contents = contents.replace("$(" + name + ")", value).replace("${" + name + "}", value)
    entitlements = plist_decode(contents) if contents.strip() else {}
    if "application-identifier" in entitlements:
        return contents
    entitlements["application-identifier"] = prefix + bundle_id
    return plist_encode(entitlements)

def _apple_resource_path(ctx, path):
    path = _apple_script_output_path(ctx, path)
    if not path or path.startswith("/") or (path.startswith(".") and not path.startswith("../")):
        return path
    package = ctx["label"]["package"]
    if package and (path == package or path.startswith(package + "/")):
        return path
    return _package_relative(ctx, path)

def _apple_workspace_relative(path):
    prefix = workspace_root() + "/"
    return path[len(prefix):] if path.startswith(prefix) else path

def _apple_workspace_absolute(path):
    return path if path.startswith("/") else workspace_root() + "/" + path

def _apple_is_directory(path):
    return host_directory_exists(_apple_host_path(path), no_follow = True)

def _apple_resource_tree_files(path):
    files = [file for file in glob([path + "/**"]) if file != path]
    if files:
        return files
    absolute = _apple_host_path(path)
    if not _apple_is_directory(path):
        return []
    return [path + file[len(absolute):] for file in host_command([host_which("find"), absolute, "-type", "f"]).split("\n") if file]

def _apple_resource_models(path):
    if path.endswith(".xcdatamodeld") and _apple_is_directory(path):
        return [path]
    if not _apple_is_directory(path):
        return []
    absolute = _apple_host_path(path)
    return [path + model[len(absolute):] for model in host_command([host_which("find"), absolute, "-type", "d", "-name", "*.xcdatamodeld"]).split("\n") if model]

def _apple_resource_output_prefix(source, resource_root, preserve_root):
    if _apple_is_directory(resource_root):
        rel = source[len(resource_root) + 1:] if source.startswith(resource_root + "/") else _basename(source)
        if preserve_root or resource_root.endswith(".bundle") or resource_root.endswith(".lproj"):
            return _basename(resource_root) + "/" + rel
        return rel
    parent = _basename(_parent_dir(source))
    if parent.endswith(".lproj"):
        return parent + "/" + _basename(source)
    return _basename(source)

def _apple_resource_paths(ctx, raw_resources):
    resources = []
    literal = ctx["attr"].get("_literal_resources")
    for raw in raw_resources:
        resolved = _apple_resource_path(ctx, raw)
        if not literal and not resolved.startswith("/") and ("*" in resolved or "?" in resolved or "[" in resolved):
            resources.extend(glob([resolved]))
        elif resolved:
            resources.append(resolved)
    return resources

def _apple_materialize_resources(ctx, raw_resources, destination, platform, minimum_os, xcode_developer_dir, module_name, identifier_prefix, raw_structured_resources = [], merged_trees = {}, watch_storyboards = None):
    resources = _apple_resource_paths(ctx, raw_resources)
    external = {}

    def snapshot(path):
        if path not in external:
            if path.startswith("/") and path.endswith(".bundle"):
                output = declare_output("external-inputs/absolute/" + content_sha256(path) + "/" + _basename(path))
                materialize_host_tree(host_path_canonicalize(path), output, display_name = "Snapshot " + _basename(path))
                external[path] = output
            else:
                external[path] = _apple_external_input(ctx, path)
        return external[path]

    resources = _unique([snapshot(resource) for resource in resources])
    structured_resources = {}
    for raw in raw_structured_resources:
        resolved = _apple_resource_path(ctx, raw)
        if resolved:
            structured_resources[snapshot(resolved)] = True
    if not resources and not merged_trees:
        return []

    resource_trees = {resource: True for resource in resources if resource.endswith(".bundle") or resource.endswith(".help") or resource in structured_resources or (resource.endswith(".nib") and _apple_is_directory(resource))}
    for key in ["prebuild_actions", "prepackage_actions"]:
        for encoded in (ctx.get("attr") or {}).get(key) or []:
            for output in json_decode(encoded).get("outputs") or []:
                output = _apple_script_output_path(ctx, output)
                if output.endswith(".bundle") or output in structured_resources:
                    resource_trees[output] = True
    models = []
    for resource in resources:
        if resource in resource_trees:
            continue
        for model in _apple_resource_models(resource):
            if model not in models:
                models.append(model)

    output_by_path = {}
    outputs = []
    staged_resources = {}
    merged_resource_trees = {}

    def declare_resource_output(relative, source):
        output = declare_output(destination + "/" + relative)
        previous = output_by_path.get(output)
        if previous and previous != source:
            fail(ctx["label"]["id"] + ": resource output collision for `" + relative + "` between `" + previous + "` and `" + source + "`")
        output_by_path[output] = source
        root, _, leaf = relative.partition("/")
        if leaf and root in merged_trees:
            layer = "after" if root in merged_resource_trees else "before"
            stage = declare_output("FrameworkResources/" + layer + "/" + root)
            if stage not in staged_resources:
                staged_resources[stage] = []
                copy_path([], stage, kind = "tree")
            staged = stage + "/" + leaf
            if staged not in staged_resources[stage]:
                staged_resources[stage].append(staged)
            return staged
        if output not in outputs:
            outputs.append(output)
        return output

    def belongs_to_model(path):
        for model in models:
            if path == model or path.startswith(model + "/"):
                return True
        return False

    catalogs = []
    ibtool = None
    xcstringstool = None
    osacompile = None
    compiled_storyboards = {}
    for resource in resources:
        if resource in resource_trees:
            basename = _basename(resource)
            output = declare_resource_output(basename, resource)
            if basename in merged_trees:
                merged_resource_trees[basename] = resource
            else:
                copy_path([resource], output, kind = "tree", identifier = identifier_prefix + "_generated_tree_" + basename, source_files = _action_source_files([resource]))
            continue
        source_files = _apple_resource_tree_files(resource) if _apple_is_directory(resource) else [resource]
        for source in source_files:
            catalog = _apple_asset_catalog_root(source)
            if catalog:
                if source != catalog + "/Contents.json" and catalog not in catalogs:
                    catalogs.append(catalog)
                continue
            if belongs_to_model(source):
                continue
            relative = _apple_resource_output_prefix(source, resource, resource in structured_resources)
            if source.endswith(".applescript"):
                if osacompile == None:
                    osacompile = _resolve_osacompile(xcode_developer_dir)
                output = declare_resource_output(relative[:-len(".applescript")] + ".scpt", source)
                run_action(
                    display_name = "Compile " + _basename(source),
                    source_files = _action_source_files([source]),
                    argv = [osacompile["path"], "-l", "AppleScript", "-d", "-o", output, source],
                    inputs = [source],
                    outputs = [output],
                    create_dirs = [_parent_dir(output)],
                    env = osacompile["env"], requires_toolchain = _apple_requires(osacompile),
                    toolchain_identity = osacompile["identity"],
                    identifier = identifier_prefix + "_applescript_" + source,
                )
                continue
            if source.endswith(".xcstrings"):
                if xcstringstool == None:
                    xcstringstool = _resolve_xcstringstool(xcode_developer_dir)
                output_dir = ctx["build_dir"] + "/" + destination
                absolute_source = _apple_host_path(source)
                # Languages and plural forms determine the outputs during analysis.
                host_file_sha256(absolute_source)
                generated_paths = host_cached_command([xcstringstool["path"], "compile", "--dry-run", "--output-directory", _apple_workspace_absolute(output_dir), absolute_source], inputs = [absolute_source], env = xcstringstool["env"]).strip()
                catalog_outputs = []
                # The tool lists languages in a different order on each run.
                for path in sorted(generated_paths.split("\n")) if generated_paths else []:
                    catalog_outputs.append(declare_resource_output(path[len(_apple_workspace_absolute(output_dir)) + 1:], source))
                if catalog_outputs:
                    run_action(
                        display_name = "Compile " + _basename(source),
                        source_files = _action_source_files([source]),
                        argv = [xcstringstool["path"], "compile", "--output-directory", output_dir, source],
                        inputs = [source],
                        outputs = catalog_outputs,
                        create_dirs = [output_dir],
                        env = xcstringstool["env"], requires_toolchain = _apple_requires(xcstringstool),
                        toolchain_identity = xcstringstool["identity"],
                        depends_on_prior_actions = False,
                        identifier = identifier_prefix + "_strings_" + source,
                    )
                continue
            if source.endswith(".xib") or source.endswith(".storyboard"):
                if ibtool == None:
                    ibtool = _resolve_ibtool(xcode_developer_dir)
                source_suffix = ".storyboard" if source.endswith(".storyboard") else ".xib"
                output_suffix = ".storyboardc" if source.endswith(".storyboard") else ".nib"
                relative = relative[:len(relative) - len(source_suffix)] + output_suffix
                link_watch_storyboard = watch_storyboards != None and source_suffix == ".storyboard"
                if link_watch_storyboard:
                    output = ctx["build_dir"] + "/Intermediates/WatchStoryboards/" + relative
                    previous = compiled_storyboards.get(output)
                    if previous:
                        if previous != source:
                            fail(ctx["label"]["id"] + ": storyboard output collision for `" + relative + "` between `" + previous + "` and `" + source + "`")
                        continue
                    compiled_storyboards[output] = source
                    watch_storyboards.append(output)
                else:
                    output = declare_resource_output(relative, source)
                argv = [
                    ibtool["path"],
                    "--errors",
                    "--warnings",
                    "--notices",
                    "--module",
                    module_name,
                ]
                if platform == "ios":
                    argv.extend(["--target-device", "iphone", "--target-device", "ipad"])
                elif platform == "tvos":
                    argv.extend(["--target-device", "tv"])
                elif platform == "watchos":
                    argv.extend(["--target-device", "watch"])
                argv.extend([
                    "--minimum-deployment-target",
                    minimum_os,
                    "--output-format",
                    "human-readable-text",
                    "--compile",
                    execution_path(output),
                    source if source.startswith("/") else execution_path(source),
                ])
                run_action(
                    display_name = "Compile " + _basename(source),
                    source_files = _action_source_files([source]),
                    argv = argv,
                    inputs = [source],
                    outputs = [output],
                    create_dirs = [_parent_dir(output)],
                    clean_paths = [output] if link_watch_storyboard else [],
                    env = ibtool["env"], requires_toolchain = _apple_requires(ibtool),
                    toolchain_identity = ibtool["identity"],
                    intermediate = link_watch_storyboard,
                    depends_on_prior_actions = False,
                    identifier = identifier_prefix + "_interface_" + (relative if link_watch_storyboard else _basename(source)),
                )
                continue
            output = declare_resource_output(relative, source)
            copy_path(
                source,
                output,
                inputs = [source],
                identifier = identifier_prefix + "_copy_" + relative.replace("/", "_"),
                source_files = _action_source_files([source]),
            )

    for basename, generated in merged_trees.items():
        resource = merged_resource_trees.get(basename)
        output = declare_resource_output(basename, resource or "framework interface")
        before = declare_output("FrameworkResources/before/" + basename)
        after = declare_output("FrameworkResources/after/" + basename)
        sources = [stage for stage in [before, resource, after] if stage and (stage == resource or stage in staged_resources)]
        staged = staged_resources.get(before, []) + staged_resources.get(after, [])
        copy_path(sources + generated, output, kind = "tree", inputs = staged, source_files = _action_source_files([resource]) if resource else [])

    if models:
        momc = _resolve_momc(xcode_developer_dir)
        swiftc = _resolve_swiftc(platform, "simulator" if platform == "macos" else (ctx["attr"].get("sdk_variant") or "simulator"), xcode_developer_dir)
        destination_path = ctx["build_dir"] + "/" + destination
        for model in models:
            model_name = _basename(model)[:len(_basename(model)) - len(".xcdatamodeld")]
            output = declare_resource_output(model_name + ".momd", model)
            model_inputs = _apple_resource_tree_files(model)
            run_action(
                display_name = "Compile Core Data model · " + model_name,
                source_files = _action_source_files(model_inputs),
                argv = [
                    momc["path"],
                    "--sdkroot",
                    swiftc["sdk_path"],
                    "--" + swiftc["sdk_name"] + "-deployment-target",
                    minimum_os,
                    "--module",
                    module_name,
                    model,
                    destination_path,
                ],
                inputs = model_inputs,
                outputs = [output],
                create_dirs = [destination_path],
                env = momc["env"], requires_toolchain = _apple_requires(momc),
                toolchain_identity = momc["identity"],
                identifier = identifier_prefix + "_model_" + model_name,
            )
    if catalogs:
        actool = _resolve_actool(xcode_developer_dir)
        sdk_variant = (ctx.get("attr") or {}).get("sdk_variant") or "simulator"
        output_dir = ctx["build_dir"] + "/" + destination
        asset_car = declare_resource_output("Assets.car", catalogs[0])
        run_action(
            display_name = "Compile asset catalogs · " + module_name,
            source_files = _action_source_files(catalogs),
            argv = [actool["actool_path"]] + _apple_actool_paths(catalogs) + [
                "--compile",
                execution_path(output_dir),
                "--platform",
                _apple_actool_platform(platform, sdk_variant),
                "--minimum-deployment-target",
                minimum_os,
            ],
            inputs = catalogs,
            outputs = [asset_car],
            create_dirs = [output_dir],
            env = actool["env"], requires_toolchain = _apple_requires(actool),
            toolchain_identity = actool["identity"],
            depends_on_prior_actions = False,
            identifier = identifier_prefix + "_asset_catalogs",
        )
    return outputs

def _apple_asset_catalog_root(path):
    index = path.find(".xcassets/")
    if index >= 0:
        return path[:index + len(".xcassets")]
    return path if path.endswith(".xcassets") else ""

_WATCH_STORYBOARD_PLISTS = ["Interface.plist", "Interface-glance.plist", "Interface-notification.plist"]

def _apple_watch_path_key(path):
    return unicode_normalize(path.lower())

def _apple_watch_storyboard_prefixes(storyboards):
    directories = [_basename(_parent_dir(storyboard)) for storyboard in storyboards]
    return _unique([directory + "/" if directory.endswith(".lproj") else "" for directory in directories])

def _apple_watch_storyboard_link_argv(ibtool, minimum_os, destination, storyboards, module = ""):
    return [ibtool["path"], "--errors", "--warnings", "--notices"] + (["--module", module] if module else []) + [
        "--target-device", "watch", "--minimum-deployment-target", minimum_os,
        "--output-format", "human-readable-text", "--link", execution_path(destination),
    ] + [execution_path(storyboard) for storyboard in storyboards]

def _apple_check_watch_storyboard_collisions(ctx, bundle, files, reserved):
    resources = {path: _apple_watch_path_key(path) for path in files}
    for relative in reserved:
        output = bundle + "/" + relative
        output_key = _apple_watch_path_key(output)
        absolute = _apple_workspace_absolute(output)
        for resource, resource_key in resources.items():
            overlaps = resource_key == output_key or resource_key.startswith(output_key + "/")
            obscures = output_key.startswith(resource_key + "/") and (not _apple_is_directory(resource) or host_path_exists(absolute) or host_symlink_target(absolute))
            if overlaps or obscures:
                fail(ctx["label"]["id"] + ": resource output collision for `" + relative + "` with the WatchKit storyboard linker")

def apple_watch_storyboards_link_plan(ctx):
    args = ctx["args"]
    bundle = ctx["outputs"][0]
    _apple_check_watch_storyboard_collisions(ctx, bundle, args["files"], args["reserved"])
    ibtool = args["ibtool"]
    # The linker can omit plists. Publish the sandbox's bundle tree so omitted
    # outputs cannot survive from an old build.
    run_action(
        display_name = "Link WatchKit storyboards · " + args["module"],
        argv = _apple_watch_storyboard_link_argv(ibtool, args["minimum_os"], bundle, args["storyboards"]),
        inputs = ctx["inputs"],
        outputs = [bundle],
        sandbox = "copied-inputs",
        env = ibtool["env"], requires_toolchain = _apple_requires(ibtool),
        toolchain_identity = ibtool["identity"],
        identifier = "apple_resource_bundle_link_storyboards_" + args["module"],
    )

def apple_watch_application_storyboards_plan(ctx):
    args = ctx["args"]
    bundle = args["bundle"]
    linked = args["linked"]
    _apple_check_watch_storyboard_collisions(ctx, bundle, args["files"], args["reserved"])
    emitted = [relative for relative in args["reserved"] if host_file_exists(_apple_workspace_absolute(linked + "/" + relative))]
    if args["cleanup_files"] != None:
        _apple_remove_undeclared_bundle_entries(ctx, bundle, args["cleanup_files"] + [bundle + "/" + relative for relative in emitted], args["cleanup_identifier"])
    if emitted:
        copy_path([linked + "/" + relative for relative in emitted], bundle, kind = "files", strip_prefix = linked, display_name = "Install linked WatchKit storyboards")

def _apple_install_watch_application_storyboards(plan, resource_files, cleanup_files = None, cleanup_identifier = ""):
    expand_actions(
        implementation = "apple_watch_application_storyboards_plan",
        inputs = resource_files + [plan["linked"]],
        outputs = [],
        args = dict(plan, cleanup_files = cleanup_files, cleanup_identifier = cleanup_identifier),
    )

def _apple_watch_cleanup_protected(stale, protected):
    folded = _apple_watch_path_key(stale)
    for file, key in protected.items():
        if file == stale or file.startswith(stale + "/") or stale.startswith(file + "/"):
            return True
        if key == folded or key.startswith(folded + "/") or folded.startswith(key + "/"):
            stale_parts = stale.split("/")
            file_parts = file.split("/")
            depth = min(len(stale_parts), len(file_parts))
            actual = _apple_workspace_absolute("/".join(stale_parts[:depth]))
            declared = _apple_workspace_absolute("/".join(file_parts[:depth]))
            if not (host_path_exists(declared) or host_symlink_target(declared)):
                continue
            parent = host_path_canonicalize(_parent_dir(actual))
            if host_path_canonicalize(_parent_dir(declared)) != parent:
                continue
            names = host_read_dir(parent)
            if _basename(actual) == _basename(declared) or _basename(declared) not in names:
                return True
    return False

def apple_watch_storyboards_cleanup_plan(ctx):
    args = ctx["args"]
    path = args["bundle"]
    absolute = _apple_workspace_absolute(path)
    ancestor = ""
    for part in path.split("/"):
        ancestor = part if not ancestor else ancestor + "/" + part
        if host_symlink_target(_apple_workspace_absolute(ancestor)):
            return
    protected = {file: _apple_watch_path_key(file) for file in args["protected"]}
    directories = [path] + [path + "/" + entry for entry in host_read_dir(absolute) if entry.endswith(".lproj")]
    for directory in directories:
        if host_symlink_target(_apple_workspace_absolute(directory)):
            continue
        for entry in host_read_dir(_apple_workspace_absolute(directory)):
            if entry not in _WATCH_STORYBOARD_PLISTS:
                continue
            stale = directory + "/" + entry
            if not _apple_watch_cleanup_protected(stale, protected) and not _apple_is_directory(stale):
                prepare_path(stale, kind = "unlink", identifier = "apple_resource_bundle_stale_" + stale)

def _apple_create_resource_bundle(ctx, resources, structured_resources, bundle_name, bundle_id, platform, minimum_os, xcode_developer_dir, module_name, script_outputs = []):
    name = bundle_name if bundle_name.endswith(".bundle") else bundle_name + ".bundle"
    macos = platform in ("macos", "macosx")
    contents = "Contents/" if macos else ""
    path = ctx["build_dir"] + "/" + name
    absolute_path = workspace_root() + "/" + path
    if macos and host_path_exists(absolute_path):
        has_flat_entries = any([entry != "Contents" for entry in host_read_dir(absolute_path)])
        has_bundle_plist = host_file_exists(absolute_path + "/Contents/Info.plist")
        if has_flat_entries or not has_bundle_plist:
            prepare_path(path, kind = "remove", identifier = "apple_resource_bundle_remove_flat_" + module_name)
    watch_storyboards = [] if platform == "watchos" else None
    files = _apple_materialize_resources(
        ctx,
        resources,
        name + "/Contents/Resources" if macos else name,
        platform,
        minimum_os,
        xcode_developer_dir,
        module_name,
        "apple_resource_bundle_" + module_name,
        structured_resources,
        watch_storyboards = watch_storyboards,
    )
    info = declare_output(name + "/" + contents + "Info.plist")
    if info in files:
        fail(ctx["label"]["id"] + ": resource bundle `" + name + "` supplies an Info.plist that conflicts with generated bundle metadata")
    write_path(info, _render_plist({
        "CFBundleDevelopmentRegion": "en",
        "CFBundleIdentifier": _xml_escape(bundle_id),
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": _xml_escape(name[:len(name) - len(".bundle")]),
        "CFBundlePackageType": "BNDL",
        "MinimumOSVersion": minimum_os,
        "DTPlatformName": _apple_sdk_name(platform, ctx["attr"].get("sdk_variant") or "simulator"),
    }, {}, {
        "CFBundleSupportedPlatforms": [_apple_supported_platform(_apple_sdk_name(platform, ctx["attr"].get("sdk_variant") or "simulator"))],
    }))
    files.append(info)
    if platform == "watchos":
        path_key = _apple_watch_path_key(path)
        path_depth = len(path.split("/"))
        for output in script_outputs:
            if output == path or output.startswith(path + "/"):
                files.append(output)
            else:
                output_key = _apple_watch_path_key(output)
                if output_key == path_key or output_key.startswith(path_key + "/"):
                    corrected = "/".join([path] + output.split("/")[path_depth:])
                    fail(ctx["label"]["id"] + ": script output `" + output + "` must use the bundle path spelling `" + corrected + "`")
        files = _unique(files)
    if watch_storyboards:
        bundle = declare_output(name)
        prefixes = _apple_watch_storyboard_prefixes(watch_storyboards)
        for prefix in prefixes:
            for output in script_outputs:
                if _apple_watch_path_key(bundle + "/" + prefix).startswith(_apple_watch_path_key(output) + "/"):
                    fail(ctx["label"]["id"] + ": script output `" + output + "` overlaps WatchKit storyboard linking; declare the individual generated files instead")
        expand_actions(
            implementation = "apple_watch_storyboards_link_plan",
            inputs = files + watch_storyboards,
            outputs = [bundle],
            args = {"files": files, "reserved": [prefix + plist for prefix in prefixes for plist in _WATCH_STORYBOARD_PLISTS],
                    "storyboards": sorted(watch_storyboards), "ibtool": _resolve_ibtool(xcode_developer_dir),
                    "minimum_os": minimum_os, "module": module_name},
        )
        files = [bundle]
    elif platform == "watchos":
        expand_actions(
            implementation = "apple_watch_storyboards_cleanup_plan",
            inputs = files,
            outputs = [],
            args = {"bundle": path, "protected": files + _apple_resource_script_outputs(ctx, ctx["attr"], ["postbuild_actions"])},
        )
    return _apple_resource_bundle(path, files, ctx["label"]["id"], contents + "_CodeSignature/CodeResources")

def _apple_resource_script_outputs(ctx, attrs, keys = ["prebuild_actions", "prepackage_actions"]):
    return ["/".join([part for part in output.split("/") if part and part != "."]) for key in keys for encoded in attrs.get(key) or [] for output in _apple_reconcile_build_action(ctx, json_decode(encoded)).get("outputs") or []]

def _apple_resource_bundle_target_impl(ctx):
    attrs = _resolve_attrs(ctx, ctx["attr"], ctx["label"]["id"], ["bundle_name"])
    _apple_run_prebuild_actions(ctx, attrs)
    _apple_run_prepackage_actions(ctx, attrs, [])
    platform = attrs["platform"]
    minimum_os = attrs.get("minimum_os") or "13.0"
    bundle_name = attrs.get("bundle_name") or ctx["label"]["name"]
    module_name = _apple_swift_module_name(bundle_name)
    own_bundle = _apple_create_resource_bundle(
        ctx,
        attrs.get("resources") or [],
        attrs.get("structured_resources") or [],
        bundle_name,
        attrs.get("bundle_id") or ("dev.struo." + module_name + ".resources"),
        platform,
        minimum_os,
        attrs.get("xcode_developer_dir") or "",
        module_name,
        _apple_resource_script_outputs(ctx, attrs) if platform == "watchos" else [],
    )
    own_bundle["files"] = _unique(own_bundle["files"] + _apple_run_postbuild_actions(ctx, attrs, own_bundle["files"], own_bundle["path"]))
    return {
        "label_id": ctx["label"]["id"],
        "transitive_resource_bundles": _apple_collect_resource_bundles(_apple_native_deps(ctx), [own_bundle]),
    }

def _xml_escape(value):
    return value.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace("\"", "&quot;").replace("'", "&apos;")

# Like swift-build's ProcessProductEntitlementsTaskAction for a macOS test
# run: a sandboxed host needs these to reach testmanagerd and read its test
# configuration. The test signs its own copy so the built application keeps
# its entitlements.
_APPLE_TEST_HOST_ENTITLEMENTS = {
    "com.apple.security.temporary-exception.files.absolute-path.read-only": ["/"],
    "com.apple.security.temporary-exception.mach-lookup.global-name": ["com.apple.testmanagerd", "com.apple.dt.testmanagerd.runner", "com.apple.coresymbolicationd"],
}

def _apple_sandboxed_test_host(ctx, host_application, xcode_developer_dir):
    contents = host_application.get("signing_entitlements_content") or ""
    if not contents or (plist_decode(contents) or {}).get("com.apple.security.app-sandbox") != True:
        return host_application
    source = host_application["app_path"]
    copy_dir = "TestHost/" + _basename(source)
    copy = ctx["build_dir"] + "/" + copy_dir
    executable = copy + host_application["app_executable"][len(source):]
    copied = [declare_output(copy_dir + file[len(source):]) for file in host_application.get("app_files") or [] if file.startswith(source + "/")]
    copy_path(source, copy, kind = "tree", inputs = host_application.get("app_files") or [], identifier = "apple_test_host_copy:" + ctx["label"]["id"], source_files = _action_source_files([source]))
    entitlements = declare_output("TestHost/entitlements.plist")
    write_path(entitlements, _apple_plist_merge(contents, _APPLE_TEST_HOST_ENTITLEMENTS), display_name = "Prepare test host entitlements · " + ctx["label"]["name"])
    # Sign with the identity that signed the application, so a development
    # signed host keeps the identity its profile and entitlements belong to.
    codesign = host_application.get("codesign") or _resolve_codesign(xcode_developer_dir)
    signature = declare_output(copy_dir + "/Contents/_CodeSignature/CodeResources")
    run_action(
        display_name = "Sign test host · " + ctx["label"]["name"],
        source_files = _action_source_files([source]),
        argv = _apple_codesign_argv(codesign, copy, entitlements),
        inputs = _unique(copied + [entitlements]) + _apple_sdk_inputs(),
        outputs = [executable, signature],
        env = codesign["env"], requires_toolchain = _apple_requires(codesign),
        toolchain_identity = codesign["identity"],
        identifier = "apple_test_host_codesign:" + ctx["label"]["id"],
    )
    return dict(host_application, app_path = copy, app_executable = executable, app_files = _unique(copied + [executable, signature]))

def _apple_xctestrun(module_name, test_bundle_path, host_application, xctest_framework_dir, xctest_usr_lib_dir, test_env = {}, test_arguments = [], skipped_tests = [], framework_bundle_dir = "Frameworks"):
    host_path = workspace_root() + "/" + host_application["app_path"] if host_application else xctest_framework_dir[:-len("/Frameworks")] + "/Xcode/Agents/xctest"
    bundle_path = workspace_root() + "/" + test_bundle_path
    values = {
        "module": _xml_escape(module_name),
        "bundle": _xml_escape(bundle_path),
        "host": _xml_escape(host_path),
        "frameworks": _xml_escape(xctest_framework_dir),
        "libraries": _xml_escape(xctest_usr_lib_dir),
        "products": _xml_escape(workspace_root() + "/.struo/out"),
        "host_settings": "",
        "host_environment": "",
    }
    test_env = dict(test_env)
    if host_application:
        values["frameworks"] = _xml_escape(workspace_root() + "/" + host_application["app_path"] + "/" + framework_bundle_dir + ":" + xctest_framework_dir)
        values["host_settings"] = "<key>IsAppHostedTestBundle</key><true/><key>TestHostBundleIdentifier</key><string>" + _xml_escape(host_application.get("bundle_id") or "") + "</string>"
        test_env["DYLD_INSERT_LIBRARIES"] = xctest_usr_lib_dir + "/libXCTestBundleInject.dylib" + ((":" + test_env["DYLD_INSERT_LIBRARIES"]) if test_env.get("DYLD_INSERT_LIBRARIES") else "")
        values["host_environment"] = "<key>XCInjectBundleInto</key><string>" + _xml_escape(workspace_root() + "/" + host_application["app_executable"]) + "</string>"
    environment_entries = []
    for key in sorted(test_env.keys()):
        environment_entries.append("      <key>" + _xml_escape(key) + "</key><string>" + _xml_escape(test_env[key]) + "</string>")
    values["test_environment"] = "\n".join(environment_entries)
    command_line_arguments = list(test_arguments)
    for key in ["AppleLanguages", "AppleLocale"]:
        if test_env.get(key):
            command_line_arguments.extend(["-" + key, test_env[key]])
    values["command_line_arguments"] = "".join(["<string>" + _xml_escape(argument) + "</string>" for argument in command_line_arguments])
    values["skipped_tests"] = "".join(["<string>" + _xml_escape(test) + "</string>" for test in skipped_tests])
    return """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>{module}</key>
  <dict>
    <key>ProductModuleName</key><string>{module}</string>
    <key>TestBundlePath</key><string>{bundle}</string>
    <key>TestExecutionOrdering</key><string>ordered</string>
    {host_settings}
    <key>TestHostPath</key><string>{host}</string>
    <key>IsUITestBundle</key><false/>
    <key>IsXCTRunnerHostedTestBundle</key><false/>
    <key>CommandLineArguments</key><array>{command_line_arguments}</array>
    <key>SkipTestIdentifiers</key><array>{skipped_tests}</array>
    <key>DependentProductPaths</key>
    <array><string>{bundle}</string><string>{host}</string></array>
    <key>TestingEnvironmentVariables</key>
    <dict>
      {host_environment}
      <key>DYLD_LIBRARY_PATH</key><string>{libraries}</string>
      <key>DYLD_FRAMEWORK_PATH</key><string>{frameworks}</string>
      <key>__XCODE_BUILT_PRODUCTS_DIR_PATHS</key><string>{products}</string>
{test_environment}
    </dict>
  </dict>
  <key>__xctestrun_metadata__</key>
  <dict><key>FormatVersion</key><integer>1</integer></dict>
</dict>
</plist>
""".format(**values)

def _apple_ui_xctestrun(module_name, test_bundle_path, runner_application_path, runner_bundle_id, target_application, xctest_framework_dir, xctest_usr_lib_dir, test_env = {}, test_arguments = [], skipped_tests = []):
    bundle_path = workspace_root() + "/" + test_bundle_path
    runner_path = workspace_root() + "/" + runner_application_path
    target_path = workspace_root() + "/" + target_application["app_path"]
    command_line_arguments = list(test_arguments)
    target_arguments = []
    for key in ["AppleLanguages", "AppleLocale"]:
        if test_env.get(key):
            command_line_arguments.extend(["-" + key, test_env[key]])
            target_arguments.extend(["-" + key, test_env[key]])
    environment_entries = []
    for key in sorted(test_env.keys()):
        environment_entries.append("      <key>" + _xml_escape(key) + "</key><string>" + _xml_escape(test_env[key]) + "</string>")
    values = {
        "module": _xml_escape(module_name),
        "bundle": _xml_escape(bundle_path),
        "runner": _xml_escape(runner_path),
        "runner_bundle_id": _xml_escape(runner_bundle_id),
        "target": _xml_escape(target_path),
        "frameworks": _xml_escape(xctest_framework_dir),
        "libraries": _xml_escape(xctest_usr_lib_dir),
        "products": _xml_escape(workspace_root() + "/.struo/out"),
        "command_line_arguments": "".join(["<string>" + _xml_escape(argument) + "</string>" for argument in command_line_arguments]),
        "target_arguments": "".join(["<string>" + _xml_escape(argument) + "</string>" for argument in target_arguments]),
        "skipped_tests": "".join(["<string>" + _xml_escape(test) + "</string>" for test in skipped_tests]),
        "test_environment": "\n".join(environment_entries),
    }
    return """<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>{module}</key>
  <dict>
    <key>ProductModuleName</key><string>{module}</string>
    <key>TestBundlePath</key><string>{bundle}</string>
    <key>TestExecutionOrdering</key><string>ordered</string>
    <key>TestHostPath</key><string>{runner}</string>
    <key>TestHostBundleIdentifier</key><string>{runner_bundle_id}</string>
    <key>IsUITestBundle</key><true/>
    <key>IsXCTRunnerHostedTestBundle</key><true/>
    <key>UITargetAppPath</key><string>{target}</string>
    <key>CommandLineArguments</key><array>{command_line_arguments}</array>
    <key>UITargetAppCommandLineArguments</key><array>{target_arguments}</array>
    <key>SkipTestIdentifiers</key><array>{skipped_tests}</array>
    <key>DependentProductPaths</key>
    <array><string>{bundle}</string><string>{target}</string><string>{runner}</string></array>
    <key>TestingEnvironmentVariables</key>
    <dict>
      <key>DYLD_LIBRARY_PATH</key><string>{libraries}</string>
      <key>DYLD_FRAMEWORK_PATH</key><string>{frameworks}</string>
      <key>__XCODE_BUILT_PRODUCTS_DIR_PATHS</key><string>{products}</string>
{test_environment}
    </dict>
  </dict>
  <key>__xctestrun_metadata__</key>
  <dict><key>FormatVersion</key><integer>1</integer></dict>
</dict>
</plist>
""".format(**values)

def _apple_supported_platform(sdk_name):
    names = {
        "macosx": "MacOSX",
        "iphoneos": "iPhoneOS",
        "iphonesimulator": "iPhoneSimulator",
        "appletvos": "AppleTVOS",
        "appletvsimulator": "AppleTVSimulator",
        "watchos": "WatchOS",
        "watchsimulator": "WatchSimulator",
        "xros": "XROS",
        "xrsimulator": "XRSimulator",
    }
    name = names.get(sdk_name)
    if not name:
        fail("no supported-platform property-list value for Apple SDK `" + sdk_name + "`")
    return name

def _apple_collect_swift_plugins(deps):
    dylibs = []
    executables = []
    for dep in deps:
        for dylib in dep.get("transitive_plugin_dylibs") or []:
            if dylib and dylib not in dylibs:
                dylibs.append(dylib)
        dylib = dep.get("plugin_dylib")
        if dylib and dylib not in dylibs:
            dylibs.append(dylib)
        for descriptor in dep.get("transitive_plugin_executables") or []:
            if descriptor and descriptor not in executables:
                executables.append(descriptor)
        executable = dep.get("plugin_executable") or ""
        module_name = dep.get("plugin_module_name") or ""
        if executable and module_name:
            descriptor = executable + "#" + module_name
            if descriptor not in executables:
                executables.append(descriptor)
    return dylibs, executables

def _apple_add_swift_plugin_args(argv, plugin_dylibs, plugin_executables):
    for dylib in plugin_dylibs:
        argv.extend(["-load-plugin-library", dylib])
    for descriptor in plugin_executables:
        argv.extend(["-Xfrontend", "-load-plugin-executable", "-Xfrontend", descriptor])

def _apple_swift_plugin_inputs(plugin_dylibs, plugin_executables):
    inputs = list(plugin_dylibs)
    for descriptor in plugin_executables:
        path = descriptor.split("#")[0]
        if path and path not in inputs:
            inputs.append(path)
    return inputs

def _apple_exports_swift_modules(deps):
    return any([dep.get("_exports_swift_modules", bool(dep.get("transitive_swiftmodule_inputs"))) for dep in deps])

def _apple_collect_swiftmodule_inputs(deps):
    inputs = []
    for dep in deps:
        for input in dep.get("transitive_swiftmodule_inputs") or []:
            if input and input not in inputs:
                inputs.append(input)
    return inputs

def _apple_swiftmodule_inputs_for_arch(inputs, arch):
    selected = []
    for input in inputs:
        if ".swiftmodule/" in input:
            module_file = _basename(input)
            if module_file != arch + ".swiftmodule" and not module_file.startswith(arch + "-"):
                continue
        selected.append(input)
    return selected

_APPLE_MACRO_MODULE_KEYS = [
    "module_dirs",
    "modulemaps",
    "header_dirs",
    "framework_search_dirs",
    "framework_files",
    "non_clang_framework_files",
    "hmaps",
    "vfs_overlays",
    "archives",
    "module_inputs",
    "resource_bundles",
]

def _apple_collect_macro_module_inputs(deps):
    """Aggregate what a test target needs to import the macros it depends on.

    A macro is a tool everywhere else, so its module, its code, and what it was
    built against reach only the targets that exercise the implementation
    rather than every consumer that expands it.
    """
    collected = {key: [] for key in _APPLE_MACRO_MODULE_KEYS}
    for dep in deps:
        for key in _APPLE_MACRO_MODULE_KEYS:
            values = collected[key]
            for value in dep.get("transitive_plugin_" + key) or []:
                if value and value not in values:
                    values.append(value)
    return collected

def _collect_dep_compile_inputs(deps, build_dir):
    """Aggregate compile-visible inputs from dep providers.

    Returns (swiftmodule_dirs, header_dirs, modulemaps, hmaps, archives,
    framework_search_dirs, framework_module_names, framework_files, sdk_frameworks,
    sdk_dylibs, linkopts, plugin_dylibs, plugin_executables).
    """
    swiftmodule_dirs = []
    header_dirs = []
    modulemaps = []
    hmaps = []
    archives = []
    framework_search_dirs = []
    framework_module_names = []
    framework_files = []
    sdk_frameworks = []
    sdk_dylibs = []
    linkopts = []
    vfs_overlays = []
    plugin_dylibs, plugin_executables = _apple_collect_swift_plugins(deps)
    for dep in deps:
        for d in dep.get("transitive_swiftmodule_dirs") or []:
            if d and d != build_dir and d not in swiftmodule_dirs:
                swiftmodule_dirs.append(d)
        for h in dep.get("transitive_exported_header_dirs") or []:
            if h and h not in header_dirs:
                header_dirs.append(h)
        for m in dep.get("transitive_modulemaps") or []:
            if m and m not in modulemaps:
                modulemaps.append(m)
        for h in dep.get("transitive_hmaps") or []:
            if h and h not in hmaps:
                hmaps.append(h)
        for ar in _transitive_list(dep.get("transitive_archives")):
            if ar and ar not in archives:
                archives.append(ar)
        for bundle in _apple_dep_framework_bundles(dep, "transitive_link_framework_bundles", False):
            framework_path = bundle.get("path") or ""
            for f in _apple_framework_compile_files(bundle):
                if f and f not in framework_files:
                    framework_files.append(f)
            framework_parent = _parent_dir(framework_path)
            if framework_parent and framework_parent not in framework_search_dirs:
                framework_search_dirs.append(framework_parent)
            module_name = bundle.get("module_name") or ""
            if bundle.get("linkage") != "static" and module_name and module_name not in framework_module_names:
                framework_module_names.append(module_name)
        for bundle in _apple_dep_framework_bundles(dep, "transitive_framework_bundles", True):
            framework_path = bundle.get("path") or ""
            framework_parent = _parent_dir(framework_path)
            if framework_parent and framework_parent not in framework_search_dirs:
                framework_search_dirs.append(framework_parent)
            for f in _apple_framework_compile_files(bundle):
                if f and f not in framework_files:
                    framework_files.append(f)
        for f in dep.get("transitive_generated_headers") or []:
            if f and f not in framework_files:
                framework_files.append(f)
        for f in dep.get("transitive_exported_headers") or []:
            if f and f not in framework_files:
                framework_files.append(f)
        # Framework search directories contributed without a specific framework
        # bundle. Swift autolinks imported frameworks, so a consumer only needs
        # the search path on the compile and link lines; the framework itself is
        # embedded separately. Swift Package Manager dependency sets use this to
        # expose a directory of built frameworks (binary package products).
        for d in dep.get("transitive_framework_search_dirs") or []:
            if d and d not in framework_search_dirs:
                framework_search_dirs.append(d)
        for f in dep.get("transitive_framework_files") or []:
            if f and f not in framework_files:
                framework_files.append(f)
        for fw in dep.get("transitive_sdk_frameworks") or []:
            if fw and fw not in sdk_frameworks:
                sdk_frameworks.append(fw)
        for dy in dep.get("transitive_sdk_dylibs") or []:
            if dy and dy not in sdk_dylibs:
                sdk_dylibs.append(dy)
        for opt in dep.get("transitive_linkopts") or []:
            if opt:
                linkopts.append(opt)
        for overlay in dep.get("transitive_vfs_overlays") or []:
            if overlay and overlay not in vfs_overlays:
                vfs_overlays.append(overlay)
    return (
        swiftmodule_dirs,
        header_dirs,
        modulemaps,
        hmaps,
        archives,
        framework_search_dirs,
        framework_module_names,
        framework_files,
        sdk_frameworks,
        sdk_dylibs,
        linkopts,
        vfs_overlays,
        plugin_dylibs,
        plugin_executables,
    )

def _apple_framework_header_name(attrs, module_name):
    name = attrs.get("swift_objc_header_name")
    if name == None:
        return module_name + "-Swift.h"
    if name != _basename(name) or name in [".", ".."] or '"' in name or any([ord(ch) < 32 or ord(ch) == 127 for ch in name.elems()]):
        _diagnostic_fail("invalid_attr", "swift_objc_header_name", "The Swift Objective-C header name must be a file name without paths, quotes or control characters", "Use a file name such as " + module_name + "-Swift.h, or an empty string to omit the header")
    return name

def _apple_write_swift_framework_modulemap(path, module_name, header_name):
    entry = "header " + _json_string(header_name) if header_name else "export *"
    write_path(path, "framework module " + module_name + " {\n    " + entry + "\n}\n")

def _apple_remove_old_framework_asset_plist(ctx, attrs, framework_path, module_name):
    name = "assetcatalog-info.plist"
    old = framework_path + "/" + name
    if not host_file_exists(_apple_workspace_absolute(old)):
        return
    script_outputs = _apple_resource_script_outputs(ctx, attrs, ["prebuild_actions", "prepackage_actions", "postbuild_actions"])
    if old in script_outputs or framework_path in script_outputs:
        return
    structured = {_apple_resource_path(ctx, path): True for path in (attrs.get("structured_resources") or [])}
    for path in _apple_resource_paths(ctx, attrs.get("resources") or []):
        if not _apple_is_directory(path):
            if _apple_resource_output_prefix(path, path, False) == name:
                return
        elif path not in structured and not any([path.endswith(ext) for ext in [".bundle", ".help", ".lproj", ".nib"]]) and host_file_exists(_apple_host_path(path + "/" + name)):
            return
    prepare_path(old, kind = "unlink", identifier = "apple_framework_stale_asset_plist_" + module_name)

def _apple_mixed_framework_impl(ctx):
    attrs = _resolve_attrs(ctx, ctx["attr"], ctx["label"]["id"], ["product_name", "module_name"])
    platform = attrs["platform"]
    minimum_os = attrs.get("minimum_os") or "13.0"
    target_sdk_version = attrs.get("target_sdk_version") or minimum_os
    sdk_variant = attrs.get("sdk_variant") or "simulator"
    xcode_developer_dir = attrs.get("xcode_developer_dir") or ""
    product_name = attrs.get("product_name") or ctx["label"]["name"]
    module_name = _apple_swift_module_name(attrs.get("module_name") or product_name)
    bundle_id = attrs.get("bundle_id") or ("dev.struo." + product_name)
    resources = attrs.get("resources") or []
    structured_resources = attrs.get("structured_resources") or []
    framework_dir = product_name + ".framework"
    framework_path = ctx["build_dir"] + "/" + framework_dir
    if attrs.get("asset_catalogs"):
        _apple_remove_old_framework_asset_plist(ctx, attrs, framework_path, module_name)

    library_attrs = dict(ctx["attr"])
    library_attrs["resources"] = []
    library_attrs["structured_resources"] = []
    library_attrs["resource_bundle_name"] = ""
    library_attrs["resource_bundle_id"] = ""
    library_attrs["postbuild_actions"] = []
    library_attrs["prepackage_actions"] = []
    library_ctx = dict(ctx)
    library_ctx["attr"] = library_attrs
    framework_deps = _apple_native_deps(ctx)
    library = _apple_library_impl(library_ctx)
    (
        dep_swiftmodule_dirs,
        dep_header_dirs,
        dep_modulemaps,
        dep_hmaps,
        _dep_archives,
        dep_framework_search_dirs,
        _dep_framework_module_names,
        dep_framework_files,
        _dep_sdk_frameworks,
        _dep_sdk_dylibs,
        _dep_linkopts,
        dep_vfs_overlays,
        _dep_plugin_dylibs,
        _dep_plugin_executables,
    ) = _collect_dep_compile_inputs(framework_deps, ctx["build_dir"])

    dylib = declare_output(framework_dir + "/" + product_name)
    info_plist = declare_output(framework_dir + "/Info.plist")
    framework_files = [dylib, info_plist]
    framework_swiftmodules = []

    swiftc = _resolve_swiftc(platform, sdk_variant, xcode_developer_dir)
    triple = _apple_triple(platform, target_sdk_version, sdk_variant, _apple_default_arch(platform, sdk_variant), attrs.get("mac_catalyst") or False)
    link_argv = list(swiftc["argv"]) + [
        "-emit-library",
        "-module-name",
        module_name,
        "-target",
        triple,
        "-Xlinker",
        "-install_name",
        "-Xlinker",
        "@rpath/" + framework_dir + "/" + product_name,
        "-o",
        dylib,
    ]
    link_argv.extend(_apple_reproducible_link_flags())
    link_anchor = declare_output(module_name + "-framework-link-anchor.swift")
    write_path(link_anchor, "")
    framework_bundles = library.get("transitive_link_framework_bundles") or []
    linked_bundles = [bundle for bundle in framework_bundles if bundle.get("linkage") != "static"]
    framework_search_dirs = [_parent_dir(bundle["path"]) for bundle in linked_bundles] + list(dep_framework_search_dirs)
    framework_search_dirs, dep_link_files = _apple_framework_link_interfaces(
        framework_deps,
        _unique([search_dir for search_dir in framework_search_dirs if search_dir]),
        [file for bundle in framework_bundles for file in bundle.get("files") or []] + dep_framework_files,
    )
    for search_dir in framework_search_dirs:
        link_argv.extend(["-F", search_dir])
    for bundle in linked_bundles:
        link_argv.extend(["-framework", bundle["module_name"]])
    links_tests = library.get("xctest_support") or library.get("swift_testing") or "XCTest" in (library.get("transitive_sdk_frameworks") or [])
    if links_tests or attrs.get("_xcode_generated_test_imports"):
        if xcode_developer_dir and not swiftc.get("toolchain"):
            testing_platform_path = _developer_platform_path(xcode_developer_dir, swiftc["sdk_name"])
        else:
            testing_platform_path = _apple_sdk_platform_path(swiftc)
        testing_framework_dir = testing_platform_path + "/Developer/Library/Frameworks"
        testing_usr_lib_dir = testing_platform_path + "/Developer/usr/lib"
        link_argv.extend(["-F", testing_framework_dir, "-L", testing_usr_lib_dir])
        if links_tests:
            link_argv.extend(["-Xlinker", "-rpath", "-Xlinker", testing_framework_dir, "-Xlinker", "-rpath", "-Xlinker", testing_usr_lib_dir])
    for framework in library.get("transitive_sdk_frameworks") or []:
        link_argv.extend(["-framework", framework])
    for framework in library.get("transitive_weak_sdk_frameworks") or []:
        _apple_append_weak_framework(link_argv, framework)
    link_flags = ["-l" + name for name in library.get("transitive_sdk_dylibs") or []]
    archives = _transitive_list(library.get("transitive_archives"))
    alwayslink_archives = _apple_collect_alwayslink_archives(framework_deps)
    own_archive = library.get("archive") or ""
    if own_archive and own_archive not in alwayslink_archives:
        alwayslink_archives.append(own_archive)
    link_inputs = _unique([link_anchor] + list(archives) + dep_link_files)
    linkopts = (attrs.get("_local_linkopts") or []) + (library.get("transitive_linkopts") or [])
    if attrs.get("_xcode_batch_swift_framework"):
        linkopts, response_inputs = _apple_xcode_linker_response(linkopts)
        link_inputs = _unique(link_inputs + response_inputs)
    link_flags.extend(_apple_mixed_framework_linkopts(linkopts, framework_search_dirs, archives, link_inputs))
    link_argv.extend(link_flags)
    for path in _apple_link_option_inputs(link_flags):
        if path not in link_inputs:
            link_inputs.append(path)
    _apple_append_archives(link_argv, archives, alwayslink_archives)
    link_argv.append(link_anchor)
    run_action(
        display_name = "Link framework · " + ctx["label"]["name"],
        resources = {"memory_bytes": 2 * 1024 * 1024 * 1024},
        presentation = _apple_action_metadata(triple, platform, sdk_variant, _apple_default_arch(platform, sdk_variant)),
        source_files = _action_source_files(link_inputs),
        argv = link_argv,
        inputs = link_inputs + _apple_sdk_inputs(),
        outputs = [dylib],
        env = swiftc["env"], requires_toolchain = _apple_requires(swiftc),
        toolchain_identity = swiftc["identity"],
        identifier = "apple_framework_link_" + module_name,
    )
    link_stub = _apple_framework_link_stub(ctx, attrs, product_name, dylib, swiftc, linkopts)

    all_srcs = _unique(glob(ctx["srcs"]) + _apple_declared_source_paths(ctx))
    swift_only_interface = library.get("objc_header") and not (attrs.get("modulemap") or attrs.get("bridging_header") or library.get("exported_headers") or _filter_objc_sources(all_srcs) or _filter_c_sources(all_srcs) or _filter_cxx_sources(all_srcs))
    modulemap_source = library.get("modulemap") or ""
    modulemap = ""
    merged_trees = {}
    explicit_framework_map = []
    if swift_only_interface:
        header_name = _apple_framework_header_name(attrs, module_name)
        staged_header = ""
        if header_name:
            staged_header = declare_output("SwiftInterfaceHeader/" + header_name)
            copy_path(library["objc_header"], staged_header)
        merged_trees["Headers"] = [staged_header] if staged_header else []
        modulemap = declare_output(framework_dir + "/Modules/module.modulemap")
        _apple_write_swift_framework_modulemap(modulemap, module_name, header_name)
        framework_files.append(modulemap)
        if module_name != product_name:
            explicit_framework_map.append(modulemap)
    elif modulemap_source:
        modulemap = declare_output(framework_dir + "/Modules/module.modulemap")
        if modulemap_source != modulemap:
            copy_path(modulemap_source, modulemap, inputs = [modulemap_source], identifier = "apple_framework_modulemap_" + module_name, source_files = _action_source_files([modulemap_source]))
        framework_files.append(modulemap)

    if _filter_swift_sources(all_srcs):
        archs = attrs.get("archs") or [_apple_default_arch(platform, sdk_variant)]
        is_universal = len(archs) > 1
        for arch in archs:
            if is_universal:
                swiftmodule_source = ctx["build_dir"] + "/" + module_name + ".swiftmodule/" + arch + ".swiftmodule"
                swiftdoc_source = ctx["build_dir"] + "/" + module_name + ".swiftmodule/" + arch + ".swiftdoc"
            else:
                swiftmodule_source = ctx["build_dir"] + "/" + module_name + ".swiftmodule"
                swiftdoc_source = ctx["build_dir"] + "/" + module_name + ".swiftdoc"
            module_triple = _apple_swiftmodule_triple(platform, sdk_variant, arch, attrs.get("mac_catalyst") or False)
            module_dir = framework_dir + "/Modules/" + module_name + ".swiftmodule"
            swiftmodule = declare_output(module_dir + "/" + module_triple + ".swiftmodule")
            swiftdoc = declare_output(module_dir + "/" + module_triple + ".swiftdoc")
            copy_path(swiftmodule_source, swiftmodule, inputs = [swiftmodule_source], identifier = "apple_framework_swiftmodule_" + module_name + "_" + arch, source_files = _action_source_files([swiftmodule_source]))
            copy_path(swiftdoc_source, swiftdoc, inputs = [swiftdoc_source], identifier = "apple_framework_swiftdoc_" + module_name + "_" + arch, source_files = _action_source_files([swiftdoc_source]))
            framework_files.extend([swiftmodule, swiftdoc])
            framework_swiftmodules.append(swiftmodule)

    headers = list(library.get("exported_headers") or [])
    if library.get("objc_header") and not swift_only_interface:
        headers.append(library["objc_header"])
    seen_header_names = {}
    for header in headers:
        header_name = _basename(header)
        previous = seen_header_names.get(header_name)
        if previous and previous != header:
            fail(ctx["label"]["id"] + ": framework header collision for `" + header_name + "` between `" + previous + "` and `" + header + "`")
        seen_header_names[header_name] = header
        output = declare_output(framework_dir + "/Headers/" + header_name)
        if header != output:
            copy_path(header, output, inputs = [header], identifier = "apple_framework_header_" + module_name + "_" + header_name, source_files = _action_source_files([header]))
        framework_files.append(output)

    info_plist_contents = _render_plist({
        "CFBundleDevelopmentRegion": "en",
        "CFBundleExecutable": product_name,
        "CFBundleIdentifier": bundle_id,
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": product_name,
        "CFBundlePackageType": "FMWK",
        "CFBundleShortVersionString": "1.0",
        "CFBundleVersion": "1",
        "MinimumOSVersion": minimum_os,
        "DTPlatformName": _apple_sdk_name(platform, sdk_variant),
    }, {}, {
        "CFBundleSupportedPlatforms": [_apple_supported_platform(_apple_sdk_name(platform, sdk_variant))],
    })
    asset_catalogs = [_apple_external_input(ctx, _apple_resource_path(ctx, catalog)) for catalog in (attrs.get("asset_catalogs") or [])]
    info_plist_base = info_plist
    if asset_catalogs and not attrs.get("prepackage_actions"):
        info_plist_base = declare_output("Intermediates/AssetCatalog/Info.base.plist")
    write_path(info_plist_base, info_plist_contents)
    framework_files = _unique(framework_files + _apple_run_prepackage_actions(ctx, attrs, framework_files, framework_path))
    resource_files = _apple_materialize_resources(
        ctx,
        resources,
        framework_dir,
        platform,
        minimum_os,
        xcode_developer_dir,
        module_name,
        "apple_framework_resource_" + module_name,
        structured_resources,
        merged_trees,
    )
    framework_files.extend(resource_files)
    metal_sources = [src for src in all_srcs if src.endswith(".metal")]
    if metal_sources:
        metal_header_dirs = [_package_relative(ctx, header_dir) for header_dir in (attrs.get("exported_header_dirs") or []) + (attrs.get("private_header_dirs") or [])]
        metal_header_inputs, _ = _apple_private_header_inputs(ctx, attrs, metal_header_dirs)
        metal_header_inputs.extend([_apple_external_input(ctx, header) for header in attrs.get("project_quote_headers") or []])
        framework_files.extend(_apple_compile_metal_library(ctx, attrs, metal_sources, platform, sdk_variant, minimum_os, xcode_developer_dir, framework_dir, metal_header_inputs, "apple_framework_metal_" + module_name))

    if asset_catalogs:
        actool = _resolve_actool(xcode_developer_dir)
        asset_car = declare_output(framework_dir + "/Assets.car")
        asset_partial_plist = declare_output("Intermediates/AssetCatalog/assetcatalog-info.plist")
        run_action(
            display_name = "Compile asset catalog · " + ctx["label"]["name"],
            source_files = _action_source_files(asset_catalogs),
            argv = [actool["actool_path"]] + _apple_actool_paths(asset_catalogs) + [
                "--compile",
                execution_path(framework_path),
                "--platform",
                _apple_actool_platform(platform, sdk_variant),
                "--minimum-deployment-target",
                minimum_os,
                "--bundle-identifier",
                bundle_id,
                "--output-partial-info-plist",
                execution_path(asset_partial_plist),
            ],
            inputs = asset_catalogs,
            outputs = [asset_car, asset_partial_plist],
            create_dirs = [framework_path, _parent_dir(asset_partial_plist)],
            env = actool["env"], requires_toolchain = _apple_requires(actool),
            toolchain_identity = actool["identity"],
            depends_on_prior_actions = False,
            identifier = "apple_framework_assets_" + module_name,
        )
        # Prepackage phases receive the base plist and can edit it in place.
        expand_actions(
            implementation = "apple_info_plist_merge_plan",
            inputs = [info_plist_base, asset_partial_plist],
            outputs = [info_plist],
            args = {"base": info_plist_base, "partial": asset_partial_plist, "output": info_plist},
        )
        framework_files.append(asset_car)

    privacy_manifest = attrs.get("privacy_manifest") or ""
    if privacy_manifest:
        privacy_source = _apple_external_input(ctx, _package_relative(ctx, privacy_manifest))
        privacy_output = declare_output(framework_dir + "/PrivacyInfo.xcprivacy")
        copy_path(privacy_source, privacy_output, inputs = [privacy_source], identifier = "apple_framework_privacy_" + module_name, source_files = _action_source_files([privacy_source]))
        framework_files.append(privacy_output)

    codesign = _resolve_codesign(xcode_developer_dir)
    cs_stamp = declare_output(framework_dir + "/_CodeSignature/CodeResources")
    framework_files = _unique(framework_files + _apple_run_postbuild_actions(ctx, attrs, framework_files, framework_path))
    run_action(
        display_name = "Sign framework · " + ctx["label"]["name"],
        source_files = _action_source_files(framework_files),
        argv = _apple_codesign_argv(codesign, framework_path),
        inputs = framework_files + _apple_sdk_inputs(),
        outputs = [dylib, cs_stamp],
        env = codesign["env"], requires_toolchain = _apple_requires(codesign),
        toolchain_identity = codesign["identity"],
        identifier = "apple_framework_codesign_" + module_name,
    )
    framework_files.append(cs_stamp)

    absorbed_static_archives = archives
    own_bundle = _apple_framework_bundle(framework_path, module_name, framework_files, ctx["label"]["id"], absorbed_static_archives)
    own_bundle["binary"] = dylib
    own_bundle["link_stub"] = link_stub
    transitive_runtime_frameworks = _apple_collect_runtime_framework_bundles([library], [own_bundle])
    transitive_swiftmodule_dirs = dep_swiftmodule_dirs
    return {
        "label_id": ctx["label"]["id"],
        "swift_testing": library.get("swift_testing") or False,
        "xctest_support": library.get("xctest_support") or False,
        "framework_path": framework_path,
        "framework_module_name": module_name,
        "_xcode_clang_interface": _apple_xcode_framework_clang_interface(framework_path, modulemap, framework_files) if attrs.get("_xcode_provides_product_modulemap") else None,
        "framework_files": framework_files,
        "swiftmodule_dir": framework_path + "/Modules",
        "transitive_swiftmodule_dirs": transitive_swiftmodule_dirs,
        "transitive_swiftmodule_inputs": _collect_transitive([library] + framework_deps, "transitive_swiftmodule_inputs", framework_swiftmodules),
        # The framework already linked its private archives. Their modules are compile inputs only.
        "_exports_swift_modules": library["_exports_swift_modules"],
        "transitive_exported_header_dirs": _unique(dep_header_dirs + (library.get("transitive_exported_header_dirs") or [])),
        "transitive_exported_headers": library.get("transitive_exported_headers") or [],
        "transitive_generated_headers": [header for header in library.get("transitive_generated_headers") or [] if not swift_only_interface or header != library["objc_header"]],
        "transitive_modulemaps": _unique(explicit_framework_map + dep_modulemaps + [path for path in library.get("transitive_modulemaps") or [] if not swift_only_interface or path != modulemap_source]),
        "transitive_hmaps": dep_hmaps,
        "transitive_framework_search_dirs": dep_framework_search_dirs,
        "transitive_framework_files": dep_framework_files,
        "transitive_vfs_overlays": library.get("transitive_vfs_overlays") or [],
        "transitive_archives": [],
        "absorbed_static_archives": absorbed_static_archives,
        "transitive_link_framework_bundles": [own_bundle],
        "transitive_framework_bundles": transitive_runtime_frameworks,
        "transitive_frameworks": _apple_framework_bundle_paths(transitive_runtime_frameworks),
        "transitive_sdk_frameworks": library.get("transitive_sdk_frameworks") or [],
        "transitive_weak_sdk_frameworks": library.get("transitive_weak_sdk_frameworks") or [],
        "transitive_sdk_dylibs": library.get("transitive_sdk_dylibs") or [],
        "transitive_linkopts": [],
        "transitive_plugin_dylibs": library.get("transitive_plugin_dylibs") or [],
        "transitive_plugin_executables": library.get("transitive_plugin_executables") or [],
        "transitive_plugin_resource_inputs": library.get("transitive_plugin_resource_inputs") or [],
        "transitive_resource_bundles": library.get("transitive_resource_bundles") or [],
    }

def _apple_framework_uses_mixed_lowering(sources, attrs):
    return (
        bool(_filter_objc_sources(sources) or _filter_c_sources(sources) or _filter_cxx_sources(sources)) or
        any([source.endswith(".metal") for source in sources]) or
        any([attrs.get(key) for key in ["headers", "exported_headers", "resources", "asset_catalogs", "privacy_manifest", "modulemap", "bridging_header"]])
    )

_XCODE_LINKER_OPTION_ARITY = {
    "-alias": 2,
    "-compatibility_version": 1,
    "-current_version": 1,
    "-exported_symbols_list": 1,
    "-filelist": 1,
    "-force_load": 1,
    "-install_name": 1,
    "-order_file": 1,
    "-rpath": 1,
    "-sectcreate": 3,
    "-segprot": 3,
    "-u": 1,
    "-undefined": 1,
    "-unexported_symbols_list": 1,
    "-weak_framework": 1,
    "-weak_library": 1,
}

def _apple_xcode_normalize_linkopts(resolved_flags):
    flags = []
    skip_remaining = 0
    for index in range(len(resolved_flags)):
        if skip_remaining > 0:
            skip_remaining -= 1
            continue
        resolved = resolved_flags[index]
        if not resolved:
            continue
        if resolved == "-Xlinker" and index + 1 < len(resolved_flags):
            argument = resolved_flags[index + 1]
            if argument:
                flags.extend([resolved, argument])
            skip_remaining = 1
            continue
        if resolved == "-fprofile-instr-generate":
            # Xcode applies this Clang spelling to the final Swift driver
            # link as well. Swift exposes the equivalent instrumentation
            # through its own driver option.
            flags.append("-profile-generate")
            continue
        if resolved in ["-profile-generate", "-profile-coverage-mapping"]:
            flags.append(resolved)
            continue
        arity = _XCODE_LINKER_OPTION_ARITY.get(resolved)
        if arity != None:
            arguments = []
            for offset in range(arity):
                argument_index = index + offset + 1
                argument = resolved_flags[argument_index] if argument_index < len(resolved_flags) else ""
                if argument:
                    arguments.append(argument)
            if len(arguments) == arity:
                flags.extend(["-Xlinker", resolved])
                for argument in arguments:
                    flags.extend(["-Xlinker", argument])
            skip_remaining = arity
            continue
        if resolved.startswith("-Wl,"):
            for option in resolved[len("-Wl,"):].split(","):
                if option:
                    flags.extend(["-Xlinker", option])
            continue
        if resolved.startswith("-") and not resolved.startswith("-l") and not resolved.startswith("-L") and not resolved.startswith("-F") and resolved != "-framework":
            flags.extend(["-Xlinker", resolved])
            continue
        flags.append(resolved)
    return flags

def _apple_linker_response_arg(flag):
    return flag.startswith("@") and flag.split("/", 1)[0] not in ["@rpath", "@loader_path", "@executable_path"]

def _apple_tokenize_linker_response(contents):
    # Match the Swift driver's Unix response tokenizer: quoting and escaping
    # are local to a line, and only leading // starts a comment.
    flags = []
    lines = contents.split("\n")
    for index, line in enumerate(lines):
        if line.startswith("//"):
            continue
        if index + 1 < len(lines):
            line = line.removesuffix("\r")
        token = []
        quoted = False
        escaped = False
        for ch in line.elems():
            if escaped:
                token.append(ch)
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch in ["'", "\""]:
                quoted = not quoted
            elif not quoted and ch in " \t\r\x0b\x0c\u0085\u00a0\u1680\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000":
                if token:
                    flags.append("".join(token))
                    token = []
            else:
                token.append(ch)
        if token:
            flags.append("".join(token))
    return flags

def _apple_xcode_response_paths(flags, response_arguments, working_directory):
    result = list(flags)
    tokens = []
    forwarded = False
    for index, flag in enumerate(flags):
        if forwarded or flag != "-Xlinker":
            tokens.append((index, flag))
            forwarded = False
        else:
            forwarded = True
    file_offsets = {
        "-F": 1, "-Fsystem": 1, "-I": 1, "-L": 1,
        "-alias_list": 1, "-bundle_loader": 1, "-exported_symbols_list": 1,
        "-filelist": 1, "-force_load": 1, "-order_file": 1,
        "-sectcreate": 3, "-unexported_symbols_list": 1, "-weak_library": 1,
    }
    skip_until = 0
    directory = _apple_workspace_absolute(working_directory).rstrip("/")
    for index, (argument_index, flag) in enumerate(tokens):
        if index < skip_until:
            continue
        offset = file_offsets.get(flag, 0)
        arity = 1 if flag in _APPLE_SWIFT_DRIVER_ONE_OPERAND else _XCODE_LINKER_OPTION_ARITY.get(flag, _APPLE_FORWARDED_LINK_OPTION_ARITY.get(flag, _APPLE_LINK_OPTION_ARITY.get(flag, 0)))
        skip_until = index + arity + 1
        path_prefix = ""
        if offset and index + offset < len(tokens):
            argument_index, path = tokens[index + offset]
        elif flag.startswith(("-Fsystem", "-F", "-I", "-L")):
            path_prefix = "-Fsystem" if flag.startswith("-Fsystem") else flag[:2]
            path = flag[len(path_prefix):]
        elif not flag.startswith("-") and flag.endswith((".a", ".dylib", ".o")):
            path = flag
        else:
            continue
        if flag == "-filelist" and (response_arguments[argument_index] or response_arguments[tokens[index][0]]):
            _diagnostic_fail("invalid_attr", "linkopts", "Linker response file lists are not supported", "Pass archive and object paths explicitly instead of -filelist so Struo can track each input")
        if response_arguments[argument_index] and path and not path.startswith(("/", "@")):
            result[argument_index] = path_prefix + _apple_workspace_relative(_apple_normalize_absolute_path(directory + "/" + path))
    return result

def _apple_xcode_linker_response(flags, working_directory = "."):
    return _apple_expand_xcode_response(flags, working_directory, linker = True)

def _apple_expand_xcode_response(flags, working_directory = ".", linker = False):
    has_response_file = any([_apple_linker_response_arg(flag) for flag in flags]) if linker else _apple_swift_link_has_response_file(flags, working_directory)
    if not has_response_file:
        return flags, []
    expanded = []
    response_arguments = []
    contents = {}
    aliases = None if linker else {}
    active = {}
    kind = "Linker" if linker else "Swift"
    attribute = "linkopts" if linker else "swift_flags"
    repair = "Pass the " + ("linker" if linker else "Swift") + " flags directly or use a readable response file inside the workspace"
    root = workspace_root()
    prefix = root.rstrip("/") + "/"
    # Starlark has no while loop. Use an explicit stack and bound the total
    # expansion work, including repeated includes in an acyclic graph.
    frames = [[flags, 0, ""]]
    for _ in range(1000000):
        frame = frames[-1]
        arguments, index, response = frame
        if index == len(arguments):
            frames.pop()
            if not frames:
                inputs = list(contents.keys())
                if linker:
                    return _apple_xcode_response_paths(expanded, response_arguments, working_directory), inputs
                return expanded, inputs + list(aliases.keys())
            active.pop(response)
            continue
        flag = arguments[index]
        frame[1] = index + 1
        is_response = _apple_linker_response_arg(flag) if linker else _apple_swift_response_arg(arguments, index, working_directory)
        if not is_response:
            if linker and response and flag.startswith("-Wl,"):
                for operand in flag[len("-Wl,"):].split(","):
                    expanded.extend(["-Xlinker", operand])
                    response_arguments.extend([True, True])
            else:
                expanded.append(flag)
                if linker:
                    response_arguments.append(bool(response))
            continue
        # Like swiftc, resolve all includes from the command's working
        # directory, not from the containing response file.
        path = flag[1:]
        if response and not path.startswith("/"):
            path = _apple_workspace_absolute(working_directory).rstrip("/") + "/" + path
        absolute = _apple_workspace_absolute(path)
        if not _apple_normalize_absolute_path(absolute).startswith(prefix):
            _diagnostic_fail("invalid_attr", attribute, kind + " response file must be inside the workspace: " + path, repair)
        if not host_file_exists(absolute):
            if host_path_exists(absolute):
                _diagnostic_fail("invalid_attr", attribute, kind + " response path must be a readable regular file: " + path, repair)
            _diagnostic_fail("invalid_attr", attribute, kind + " response file is missing: " + path, repair)
        if not host_path_is_within(absolute, root):
            _diagnostic_fail("invalid_attr", attribute, kind + " response file must be inside the workspace: " + path, repair)
        canonical = _apple_workspace_relative(host_path_canonicalize(absolute))
        if not linker:
            lexical = _apple_workspace_relative(_apple_normalize_absolute_path(absolute))
            if lexical != canonical:
                aliases[lexical] = True
        if canonical in active:
            _diagnostic_fail("invalid_attr", attribute, "Cyclic " + kind.lower() + " response file: " + path, repair)
        if canonical not in contents:
            text = host_file_read(absolute, capture_errors = True, optional = True)
            if text["value"] == None or "\x00" in text["value"]:
                _diagnostic_fail("invalid_attr", attribute, kind + " response file must contain readable UTF-8 text: " + path, repair)
            contents[canonical] = _apple_tokenize_linker_response(text["value"])
        active[canonical] = True
        frames.append([contents[canonical], 0, canonical])
    _diagnostic_fail("invalid_attr", attribute, kind + " response expansion exceeds the argument limit", repair)

def _apple_framework_impl(ctx):
    framework_sources = _unique(glob(ctx["srcs"]) + _apple_declared_source_paths(ctx))
    if ctx["attr"].get("_xcode_package_wrapper") or _apple_framework_uses_mixed_lowering(framework_sources, ctx["attr"]):
        return _apple_mixed_framework_impl(ctx)
    attrs = _resolve_attrs(ctx, ctx["attr"], ctx["label"]["id"], ["product_name"])
    _reject_unsupported_attrs(attrs, ctx["label"]["id"], ["headers", "exported_headers", "resources", "asset_catalogs", "privacy_manifest"])
    platform = attrs["platform"]
    minimum_os = attrs.get("minimum_os") or "13.0"
    target_sdk_version = attrs.get("target_sdk_version") or minimum_os
    sdk_variant = attrs.get("sdk_variant") or "simulator"
    xcode_developer_dir = attrs.get("xcode_developer_dir") or ""
    product_name = attrs.get("product_name") or ctx["label"]["name"]
    module_name = attrs.get("module_name") or product_name
    bundle_id = attrs.get("bundle_id") or ("dev.struo." + product_name)
    sdk_frameworks_attr = attrs.get("sdk_frameworks") or []
    weak_sdk_frameworks = attrs.get("weak_sdk_frameworks") or []
    sdk_dylibs_attr = attrs.get("sdk_dylibs") or []
    linkopts = attrs.get("linkopts") or []
    swift_flags = _apple_xcode_compiler_flags(ctx, attrs, "swift_flags")
    if attrs.get("emit_dsym") and not _apple_swift_debug_level(swift_flags):
        swift_flags = ["-Xfrontend", "-g"] + swift_flags
    defines = attrs.get("defines") or []
    swift_defines = _unique(defines + (attrs.get("swift_defines") or []))
    clang_defines = _unique(defines + (attrs.get("clang_defines") or []))
    private_header_dirs = []
    for header_dir in (attrs.get("exported_header_dirs") or []) + (attrs.get("private_header_dirs") or []):
        resolved_header_dir = _package_relative(ctx, header_dir)
        absolute_header_dir = resolved_header_dir if resolved_header_dir.startswith("/") else workspace_root() + "/" + resolved_header_dir
        if resolved_header_dir and host_path_exists(absolute_header_dir) and resolved_header_dir not in private_header_dirs:
            private_header_dirs.append(resolved_header_dir)
    private_header_files, _ = _apple_private_header_inputs(ctx, attrs, private_header_dirs)
    project_quote_map, project_header_inputs = _apple_project_quote_map(ctx, attrs, swift_only = True)
    private_header_files = _unique(private_header_files + project_header_inputs)
    private_header_dirs = [_apple_compile_header_dir(ctx, header_dir) for header_dir in private_header_dirs]

    generated_srcs = _apple_run_prebuild_actions(ctx, attrs)
    all_srcs = _unique(glob(ctx["srcs"]) + _apple_declared_source_paths(ctx) + generated_srcs)
    swift_srcs = _filter_swift_sources(all_srcs)
    if len(swift_srcs) == 0:
        fail("apple_framework " + ctx["label"]["id"] + " has no Swift sources (.swift)")

    arch = _apple_default_arch(platform, sdk_variant)
    swiftc = _resolve_swiftc(platform, sdk_variant, xcode_developer_dir)
    triple = _apple_triple(platform, target_sdk_version, sdk_variant, arch, False)

    framework_dir = product_name + ".framework"
    dylib = declare_output(framework_dir + "/" + product_name)
    module_dir = framework_dir + "/Modules/" + module_name + ".swiftmodule"
    module_triple = _apple_swiftmodule_triple(platform, sdk_variant, arch, False)
    swiftmodule = declare_output(module_dir + "/" + module_triple + ".swiftmodule")
    swiftdoc = declare_output(module_dir + "/" + module_triple + ".swiftdoc")
    swift_module_sidecars = _apple_swift_module_sidecars(swiftmodule)
    modulemap = declare_output(framework_dir + "/Modules/module.modulemap")
    info_plist = declare_output(framework_dir + "/Info.plist")
    header_name = _apple_framework_header_name(attrs, module_name)
    # Own the whole header directory so a rename or opt-out replaces stale headers, even on a cache hit.
    headers_dir = declare_output(framework_dir + "/Headers")
    staged_header = ctx["build_dir"] + "/SwiftInterfaceHeader/" + header_name if header_name else ""
    compile_outputs = [dylib, swiftmodule, swiftdoc] + swift_module_sidecars

    deps = _apple_native_deps(ctx)
    _validate_apple_native_deps(deps, ctx["label"]["id"])
    (
        compile_swiftmodule_dirs,
        compile_header_dirs,
        dep_modulemaps,
        dep_hmaps,
        dep_archives,
        framework_search_dirs,
        framework_module_names,
        dep_framework_files,
        dep_sdk_frameworks,
        dep_sdk_dylibs,
        dep_linkopts,
        dep_vfs_overlays,
        plugin_dylibs,
        plugin_executables,
    ) = _collect_dep_compile_inputs(deps, ctx["build_dir"])
    dep_swiftmodule_inputs = _apple_collect_swiftmodule_inputs(deps)
    alwayslink_archives = _apple_collect_alwayslink_archives(deps)
    runtime_framework_bundles = _apple_collect_runtime_framework_bundles(deps)
    local_linkopts = attrs.get("_local_linkopts") or []
    response_inputs = []
    response = attrs.get("_xcode_linker_response")
    if response:
        response_flags, response_inputs = _apple_xcode_linker_response(response["flags"], working_directory = response.get("working_directory", ["."])[0])
        local_linkopts = response["prefix"] + _apple_xcode_normalize_linkopts(response_flags) + response["suffix"]
    effective_linkopts = _apple_unique_linkopts(local_linkopts + linkopts + dep_linkopts)
    for attribute, flags in [("swift_flags", swift_flags), ("linkopts", effective_linkopts)]:
        for flag in flags:
            if _apple_linker_response_arg(flag) or flag == "-emit-objc-header" or flag.split("=", 1)[0] == "-emit-objc-header-path":
                _diagnostic_fail("invalid_attr", attribute, "Swift header output flags and response files can override the framework's managed header", "Pass flags directly and use swift_objc_header_name to name or omit the public header")

    enable_testing = attrs.get("enable_testing") or False
    swift_testing = attrs.get("swift_testing") or any([dep.get("swift_testing") for dep in deps])
    xctest_support = attrs.get("xctest_support") or any([dep.get("xctest_support") for dep in deps])
    testing_framework_dir = ""
    testing_usr_lib_dir = ""
    generated_test_imports = attrs.get("_xcode_generated_test_imports")
    if swift_testing or xctest_support or generated_test_imports:
        if xcode_developer_dir and not swiftc.get("toolchain"):
            testing_platform_path = _developer_platform_path(xcode_developer_dir, swiftc["sdk_name"])
        else:
            testing_platform_path = _apple_sdk_platform_path(swiftc)
        testing_framework_dir = testing_platform_path + "/Developer/Library/Frameworks"
        testing_usr_lib_dir = testing_platform_path + "/Developer/usr/lib"
    swift_identity = ["-module-name", module_name]
    swift_target = ["-target", triple]
    swift_module_output = ["-emit-module-path", swiftmodule, "-avoid-emit-module-source-info"]
    swift_link_output = [
        "-Xlinker", "-install_name", "-Xlinker", "@rpath/" + framework_dir + "/" + product_name,
        "-o", dylib,
    ]
    swift_reproducible_link = _apple_reproducible_link_flags()
    testing_search = ["-F", testing_framework_dir, "-I", testing_usr_lib_dir] if testing_framework_dir else []
    testing_link = []
    if swift_testing or xctest_support:
        # A framework that itself imports XCTest (Quick, Nimble, RxTest, etc.)
        # needs the platform's Developer/Library/Frameworks on the framework
        # search path and the Developer usr/lib on the Swift and linker paths,
        # exactly as `apple_library` does when it declares the same attrs.
        testing_link = [
            "-F", testing_framework_dir,
            "-Xlinker", "-rpath", "-Xlinker", testing_framework_dir,
            "-I", testing_usr_lib_dir, "-L", testing_usr_lib_dir,
            "-Xlinker", "-rpath", "-Xlinker", testing_usr_lib_dir,
        ]
    elif generated_test_imports:
        testing_link = testing_search + ["-L", testing_usr_lib_dir]
    swift_search = []
    if generated_test_imports:
        swift_search.extend(["-load-plugin-library", _swift_testing_macros_plugin(swiftc["swiftc_path"])])
    if enable_testing:
        # Match rules_swift and Swift Build: `-enable-testing` on the compile
        # invocation embeds the testability information in the emitted
        # .swiftmodule so hosted test bundles can `@testable import` the
        # module. Without it, swiftc rejects the import with
        # `module '<Name>' was not compiled for testing`.
        swift_search.append("-enable-testing")
    for d in compile_swiftmodule_dirs:
        swift_search.extend(["-I", d])
    swift_search.extend(_apple_header_search_flags(compile_header_dirs + private_header_dirs, dep_hmaps, swift = True, quote_map = project_quote_map))
    for mmap in dep_modulemaps:
        swift_search.extend(["-Xcc", "-fmodule-map-file=" + mmap])
    for overlay in dep_vfs_overlays:
        swift_search.extend(["-Xcc", "-ivfsoverlay", "-Xcc", overlay])
    framework_search = []
    for d in framework_search_dirs:
        framework_search.extend(["-F", d])
    swift_search.extend(framework_search)
    _apple_disable_static_framework_autolinking(swift_search, _apple_collect_link_framework_bundles(deps), deps)
    link_flags = []
    for fw in framework_module_names:
        link_flags.extend(["-framework", fw])
    for fw in sdk_frameworks_attr:
        link_flags.extend(["-framework", fw])
    for fw in dep_sdk_frameworks:
        if fw not in sdk_frameworks_attr:
            link_flags.extend(["-framework", fw])
    for fw in weak_sdk_frameworks:
        _apple_append_weak_framework(link_flags, fw)
    link_flags.extend(["-l" + dy for dy in sdk_dylibs_attr + [dy for dy in dep_sdk_dylibs if dy not in sdk_dylibs_attr]])
    link_flags.extend(effective_linkopts)
    swift_definitions = []
    _apple_add_swift_plugin_args(swift_definitions, plugin_dylibs, plugin_executables)
    for define in swift_defines:
        swift_definitions.extend(["-D", define])
    for define in clang_defines:
        swift_definitions.extend(["-Xcc", "-D" + define])
    # Preserve the combined command's exact order for targets outside the split.
    swift_argv = list(swiftc["argv"]) + ["-emit-library", "-emit-module"] + swift_identity + swift_module_output + swift_target + ["-parse-as-library"] + swift_link_output
    if staged_header:
        swift_argv.extend(["-emit-objc-header", "-emit-objc-header-path", staged_header])
    swift_argv.extend(swift_reproducible_link + testing_link + swift_search + link_flags + swift_definitions)
    batch = attrs.get("_xcode_batch_swift_framework") and _apple_swift_link_uses_batch(swift_argv[1:] + swift_flags, swift_srcs)
    # Keep authored output kinds and nonstandard object formats on the combined
    # path. Explicit-module expansion cannot publish target products early.
    split = (
        batch and len(swift_srcs) >= 8 and
        not attrs.get("explicit_modules") and
        not attrs.get("prepackage_actions") and not attrs.get("postbuild_actions") and
        _apple_swift_can_split_framework(swift_flags)
    )
    separate_small_link = False
    if split and len(swift_srcs) <= 25:
        small_link_flags = _apple_small_framework_driver_link_flags(swift_flags)
        instrumentation = _apple_small_framework_link_instrumentation(effective_linkopts)
        split = small_link_flags != None and instrumentation != None and not response and not attrs.get("prebuild_actions")
        separate_small_link = split
    swift_inputs = _unique(swift_srcs + dep_modulemaps + dep_hmaps)
    swiftmodule_inputs = _apple_swiftmodule_inputs_for_arch(dep_swiftmodule_inputs, arch)
    swiftplugin_inputs = _apple_swift_plugin_inputs(plugin_dylibs, plugin_executables)
    link_option_inputs = _apple_link_option_inputs(link_flags, swift_flags)
    early_outputs = []
    link_stub = ""

    if split:
        _apple_write_swift_framework_modulemap(modulemap, module_name, header_name)
        binaries = _apple_framework_binary_inputs(deps)
        # Imported trees may contain both the interface and the binary.
        compile_inputs = _unique(swift_inputs + swiftmodule_inputs + [path for path in dep_framework_files if path not in binaries] + dep_vfs_overlays + private_header_files + swiftplugin_inputs)
        link_search_dirs, dep_link_files = _apple_framework_link_interfaces(
            deps,
            framework_search_dirs,
            [path for path in dep_framework_files if path in binaries or path.endswith(".framework")],
        )
        link_search = [flag for search_dir in link_search_dirs for flag in ["-F", search_dir]]
        link_inputs = _unique(dep_archives + dep_link_files + link_option_inputs + response_inputs)
        module_outputs = [swiftmodule, swiftdoc, headers_dir] + swift_module_sidecars
        swift_link_compile_flags = [
            flag for i, flag in enumerate(effective_linkopts)
            if flag in ["-profile-generate", "-profile-coverage-mapping"] and
            (i == 0 or effective_linkopts[i - 1] not in _APPLE_SWIFT_DRIVER_ONE_OPERAND)
        ]
        if separate_small_link:
            swift_link_compile_flags = instrumentation
        shared_compile = list(swiftc["argv"]) + swift_identity + swift_target + ["-parse-as-library"] + testing_search + swift_search + swift_definitions + swift_link_compile_flags + _apple_swift_link_flags(swift_flags)
        header_flags = ["-emit-objc-header", "-emit-objc-header-path", headers_dir + "/" + header_name] if header_name else []
        module_flags = ["-emit-module"] + swift_module_output + header_flags
        codegen_argv = shared_compile + ["-c", "-enable-batch-mode"] + (module_flags if separate_small_link else []) + swift_srcs
        codegen_inputs = list(compile_inputs)
        swift_object_dir = _apple_swift_link_batch_object_dir(codegen_argv, codegen_inputs, swift_srcs)
        codegen_dirs = [swift_object_dir] + ([headers_dir] if separate_small_link else [])
        objects = [swift_object_dir + "/" + str(index) + ".o" for index in range(len(swift_srcs))]
        products = [swiftmodule, swiftdoc] + swift_module_sidecars + ([headers_dir + "/" + header_name] if header_name else [])
        codegen_outputs, reuse = _apple_swift_action(ctx, attrs, swiftc, deps,
            module_products = products if platform == "macos" else None,
            incremental = None if separate_small_link else _apple_incremental_objects(swift_srcs, objects, swift_flags),
            argv = codegen_argv,
            inputs = codegen_inputs,
            outputs = [swift_object_dir] + (module_outputs if separate_small_link else []),
            clean_paths = codegen_dirs,
            create_dirs = codegen_dirs,
            depends_on_prior_actions = False,
            resources = {"memory_bytes": 4 * 1024 * 1024 * 1024},
            env = swiftc["env"],
            toolchain_identity = swiftc["identity"],
            identifier = "apple_framework_compile_" + module_name,
            display_name = "Compile Swift framework · " + module_name,
            source_files = _action_source_files(compile_inputs),
        )
        if not separate_small_link:
            module_argv = shared_compile + ["-emit-module"] + swift_module_output + _apple_swift_module_only_flags() + header_flags
            _apple_swift_action(ctx, attrs, swiftc, deps,
                module_reuse = reuse,
                argv = module_argv + swift_srcs,
                inputs = compile_inputs,
                outputs = module_outputs,
                clean_paths = [headers_dir],
                create_dirs = [headers_dir],
                depends_on_prior_actions = False,
                resources = {"memory_bytes": 4 * 1024 * 1024 * 1024},
                env = swiftc["env"],
                toolchain_identity = swiftc["identity"],
                identifier = "apple_framework_module_" + module_name,
                display_name = "Emit Swift framework module · " + module_name,
                source_files = _action_source_files(compile_inputs),
            )
        if separate_small_link:
            # Keep framework search order identical to the combined invocation.
            link_argv = list(swiftc["argv"]) + swift_identity + swift_target + ["-emit-library"] + swift_link_output + swift_reproducible_link + testing_link + link_search + link_flags + _apple_swift_link_flags(small_link_flags) + objects
            # A frontend-only -g emits object DWARF without making a linker AST entry.
            add_ast_path = _apple_swift_debug_level(small_link_flags) == "-g"
        else:
            link_argv = list(swiftc["argv"]) + swift_identity + swift_target + link_search + ["-emit-library"] + swift_link_output + swift_reproducible_link + testing_link + link_flags + _apple_swift_link_flags(swift_flags) + objects
            debug_info = [flag for flag in swift_flags if flag in _APPLE_SWIFT_DEBUG_LEVELS]
            add_ast_path = debug_info and debug_info[-1] == "-g"
        if add_ast_path:
            link_argv.extend(["-Xlinker", "-add_ast_path", "-Xlinker", swiftmodule])
            link_inputs.append(swiftmodule)
        driver_flags = small_link_flags if separate_small_link else swift_flags
        _apple_append_swift_framework_archives(link_argv, link_flags, driver_flags, dep_archives, alwayslink_archives, dep_framework_files + dep_link_files)
        run_action(
            argv = link_argv,
            inputs = _unique(link_inputs + ([swift_object_dir] if separate_small_link else codegen_outputs)) + _apple_sdk_inputs(),
            outputs = [dylib],
            depends_on_prior_actions = False,
            env = swiftc["env"], requires_toolchain = _apple_requires(swiftc),
            toolchain_identity = swiftc["identity"],
            identifier = "apple_framework_link_" + module_name,
            display_name = "Link Swift framework · " + module_name,
        )
        link_stub = _apple_framework_link_stub(ctx, attrs, product_name, dylib, swiftc, effective_linkopts)
        early_outputs = [modulemap, headers_dir, swiftmodule, swiftdoc] + ([link_stub] if link_stub else [])
    else:
        swift_argv.extend(_apple_swift_link_flags(swift_flags, batch = batch) + swift_srcs)
        # Keep archive paths out of explicit module scans even when they have no .a suffix.
        _apple_append_swift_framework_archives(swift_argv, link_flags, swift_flags, dep_archives, alwayslink_archives, dep_framework_files)
        preserve_debug = _apple_swift_debug_level(swift_flags) not in ["", "-gnone"]
        map_mode = _apple_swift_output_mode(swift_argv[1:], implicit_map = preserve_debug)
        swift_object_dir = ""
        if batch or (preserve_debug and map_mode):
            swift_object_dir = _apple_swift_link_batch_object_dir(swift_argv, swift_inputs, swift_srcs, debug = preserve_debug and not batch)
        swift_inputs = _unique(swift_inputs + dep_archives + swiftmodule_inputs + dep_framework_files + dep_vfs_overlays + private_header_files + swiftplugin_inputs + link_option_inputs + response_inputs)
        _apple_swift_action(ctx, attrs, swiftc, deps,
            argv = swift_argv,
            inputs = swift_inputs,
            outputs = compile_outputs + ([staged_header] if staged_header else []) + ([swift_object_dir] if swift_object_dir else []),
            clean_paths = [swift_object_dir] if swift_object_dir else [],
            create_dirs = [swift_object_dir] if swift_object_dir else [],
            resources = {"memory_bytes": 4 * 1024 * 1024 * 1024},
            env = swiftc["env"],
            toolchain_identity = swiftc["identity"],
            identifier = "apple_framework_compile_" + module_name,
            display_name = "Compile Swift framework · " + module_name,
            source_files = _action_source_files(swift_inputs),
        )
        copy_path([staged_header] if staged_header else [], headers_dir, kind = "tree")
        _apple_write_swift_framework_modulemap(modulemap, module_name, header_name)

    plist_entries = {
        "CFBundleDevelopmentRegion": "en",
        "CFBundleExecutable": product_name,
        "CFBundleIdentifier": bundle_id,
        "CFBundleInfoDictionaryVersion": "6.0",
        "CFBundleName": product_name,
        "CFBundlePackageType": "FMWK",
        "CFBundleShortVersionString": "1.0",
        "CFBundleVersion": "1",
        "MinimumOSVersion": minimum_os,
    }
    write_path(info_plist, _render_plist(plist_entries))

    # Ad-hoc codesign so iOS simulator's dyld accepts the dylib when
    # the embedding app loads it.
    codesign = _resolve_codesign(xcode_developer_dir)
    cs_stamp = declare_output(framework_dir + "/_CodeSignature/CodeResources")
    framework_contents = [info_plist, modulemap, headers_dir] + compile_outputs
    prepackage_outputs = _apple_run_prepackage_actions(ctx, attrs, framework_contents, ctx["build_dir"] + "/" + framework_dir)
    script_outputs = _unique(prepackage_outputs + _apple_run_postbuild_actions(ctx, attrs, framework_contents + prepackage_outputs, ctx["build_dir"] + "/" + framework_dir))
    signing_inputs = _unique(framework_contents + script_outputs)
    run_action(
        display_name = "Sign framework · " + ctx["label"]["name"],
        source_files = _action_source_files(signing_inputs),
        argv = _apple_codesign_argv(codesign, ctx["build_dir"] + "/" + framework_dir),
        inputs = signing_inputs + _apple_sdk_inputs(),
        outputs = [dylib, cs_stamp],
        env = codesign["env"], requires_toolchain = _apple_requires(codesign),
        toolchain_identity = codesign["identity"],
        identifier = "apple_framework_codesign_" + module_name,
    )

    absorbed_static_archives = _collect_transitive(deps, "transitive_archives", [])
    transitive_swiftmodule_dirs = _collect_transitive(deps, "transitive_swiftmodule_dirs", [])
    transitive_sdk_frameworks = _collect_transitive(deps, "transitive_sdk_frameworks", sdk_frameworks_attr)
    transitive_weak_sdk_frameworks = _collect_transitive(deps, "transitive_weak_sdk_frameworks", weak_sdk_frameworks)
    transitive_sdk_dylibs = _collect_transitive(deps, "transitive_sdk_dylibs", sdk_dylibs_attr)
    transitive_linkopts = _apple_collect_transitive_linkopts(deps, linkopts)
    transitive_plugin_dylibs = _collect_transitive(deps, "transitive_plugin_dylibs", plugin_dylibs)
    transitive_plugin_executables = _collect_transitive(deps, "transitive_plugin_executables", plugin_executables)

    framework_files = _unique(signing_inputs + [cs_stamp])
    own_framework_bundle = _apple_framework_bundle(
        ctx["build_dir"] + "/" + framework_dir,
        module_name,
        framework_files,
        ctx["label"]["id"],
        absorbed_static_archives,
    )
    own_framework_bundle["binary"] = dylib
    own_framework_bundle["link_stub"] = link_stub
    transitive_link_framework_bundles = [own_framework_bundle]
    transitive_framework_bundles = _apple_collect_runtime_framework_bundles(deps, [own_framework_bundle])
    public_header_deps = []
    if header_name:
        public_dep_ids = {_resolve_dep_ref(ref, ctx["label"]["package"]): True for ref in attrs.get("exported_deps") or []}
        public_header_deps = [dep for dep in deps if dep.get("label_id") in public_dep_ids]

    return {
        "label_id": ctx["label"]["id"],
        "action_completion_outputs": early_outputs,
        "swift_testing": swift_testing,
        "xctest_support": xctest_support,
        "framework_path": ctx["build_dir"] + "/" + framework_dir,
        "framework_module_name": module_name,
        "_xcode_clang_interface": _apple_xcode_framework_clang_interface(own_framework_bundle["path"], modulemap, framework_files) if attrs.get("_xcode_provides_product_modulemap") else None,
        "framework_files": framework_files,
        "swiftmodule_dir": ctx["build_dir"] + "/" + framework_dir + "/Modules",
        "transitive_swiftmodule_dirs": transitive_swiftmodule_dirs,
        "transitive_swiftmodule_inputs": _collect_transitive(deps, "transitive_swiftmodule_inputs", [swiftmodule]),
        "transitive_exported_headers": _collect_transitive(public_header_deps, "transitive_exported_headers", []),
        "transitive_generated_headers": _collect_transitive(public_header_deps, "transitive_generated_headers", []),
        "transitive_exported_header_dirs": _collect_transitive(public_header_deps, "transitive_exported_header_dirs", []),
        "transitive_modulemaps": _collect_transitive(public_header_deps, "transitive_modulemaps", [modulemap] if module_name != product_name else []),
        "transitive_hmaps": _collect_transitive(public_header_deps, "transitive_hmaps", []),
        "transitive_vfs_overlays": _collect_transitive(public_header_deps, "transitive_vfs_overlays", []),
        "transitive_archives": [],
        "absorbed_static_archives": absorbed_static_archives,
        "transitive_framework_search_dirs": framework_search_dirs,
        "transitive_framework_files": dep_framework_files,
        "transitive_link_framework_bundles": transitive_link_framework_bundles,
        "transitive_framework_bundles": transitive_framework_bundles,
        "transitive_frameworks": _apple_framework_bundle_paths(transitive_framework_bundles),
        "transitive_sdk_frameworks": transitive_sdk_frameworks,
        "transitive_weak_sdk_frameworks": transitive_weak_sdk_frameworks,
        "transitive_sdk_dylibs": transitive_sdk_dylibs,
        "transitive_linkopts": transitive_linkopts,
        "transitive_plugin_dylibs": transitive_plugin_dylibs,
        "transitive_plugin_executables": transitive_plugin_executables,
        "transitive_plugin_resource_inputs": _collect_transitive(deps, "transitive_plugin_resource_inputs", []),
    }

# Xcode's copy for `RemoveHeadersOnCopy` skips these entry names at every
# depth of the copied framework, including inside nested bundles.
_APPLE_FRAMEWORK_INTERFACE_NAMES = ["Headers", "PrivateHeaders", "Modules", "*.tbd"]

def _apple_framework_interface_file(relative):
    for part in relative.split("/"):
        for pattern in _APPLE_FRAMEWORK_INTERFACE_NAMES:
            if part.endswith(pattern[1:]) if pattern.startswith("*") else part == pattern:
                return True
    return False

def _apple_embed_framework_bundles(ctx, bundles, bundle_dir, frameworks_dir, codesign, identifier_prefix):
    stripped_frameworks = {(_resolve_dep_ref(ref, ctx["label"]["package"]) if ref.startswith("./") else ref): True for ref in ctx["attr"].get("_frameworks_without_embedded_headers") or []}
    embedded_paths = []
    embedded_stamps = []
    embedded_files = []
    destination_sources = {}
    for bundle in bundles:
        framework_path = bundle["path"]
        framework_basename = _basename(framework_path)
        previous_source = destination_sources.get(framework_basename)
        if previous_source and previous_source != framework_path:
            fail(ctx["label"]["id"] + ": framework bundle collision for `" + framework_basename + "` between `" + previous_source + "` and `" + framework_path + "`")
        destination_sources[framework_basename] = framework_path
        source_files = bundle.get("files") or [framework_path]
        framework_prefix = framework_path + "/"
        strip_interfaces = bundle.get("label_id") in stripped_frameworks or framework_basename in stripped_frameworks
        # An empty `bundle_dir` means "put the frameworks directory directly
        # in the build root" (the layout an `apple_executable` command-line
        # tool wants; `apple_application` always supplies a `.app` bundle
        # path instead).
        embedded_relative_path = (bundle_dir + "/" + frameworks_dir + "/" + framework_basename) if bundle_dir else (frameworks_dir + "/" + framework_basename)
        embed_outputs = []
        for source in source_files:
            if source == framework_path:
                embed_outputs.append(declare_output(embedded_relative_path))
                continue
            if source.startswith(framework_prefix):
                rel = source[len(framework_prefix):]
                if not strip_interfaces or not _apple_framework_interface_file(rel):
                    embed_outputs.append(declare_output(embedded_relative_path + "/" + rel))
        embedded_stamp = declare_output(embedded_relative_path)
        if embedded_stamp not in embed_outputs:
            embed_outputs.append(embedded_stamp)
        embedded_files.extend(embed_outputs)
        embedded_framework_path = ctx["build_dir"] + "/" + embedded_relative_path
        embedded_paths.append(embedded_framework_path)
        copy_path(
            framework_path,
            embedded_framework_path,
            kind = "tree",
            exclude_names = _APPLE_FRAMEWORK_INTERFACE_NAMES if strip_interfaces else [],
            inputs = source_files,
            identifier = identifier_prefix + "_copy_" + framework_basename,
            source_files = _action_source_files([framework_path]),
        )
        embedded_stamps.append(embedded_stamp)

    # Keep copies adjacent and signs adjacent so a copy/sign dependency
    # does not split every pair into its own scheduler batches.
    for embedded_framework_path, embedded_stamp in zip(embedded_paths, embedded_stamps):
        run_action(
            display_name = "Sign embedded framework · " + ctx["label"]["name"],
            source_files = _action_source_files([embedded_framework_path]),
            argv = _apple_codesign_argv(codesign, embedded_framework_path),
            inputs = [embedded_framework_path] + _apple_sdk_inputs(),
            outputs = [embedded_stamp],
            env = codesign["env"], requires_toolchain = _apple_requires(codesign),
            toolchain_identity = codesign["identity"],
            depends_on_prior_actions = False,
            identifier = identifier_prefix + "_" + _basename(embedded_framework_path),
        )
    return {
        "paths": embedded_paths,
        "stamps": embedded_stamps,
        "files": embedded_files,
    }

def _apple_embed_resource_bundles(ctx, deps, bundle_dir, codesign, identifier_prefix):
    embedded_paths = []
    embedded_stamps = []
    embedded_files = []
    destination_sources = {}
    for bundle in _apple_collect_resource_bundles(deps):
        bundle_path = bundle["path"]
        bundle_basename = _basename(bundle_path)
        previous_source = destination_sources.get(bundle_basename)
        if previous_source and previous_source != bundle_path:
            fail(ctx["label"]["id"] + ": resource bundle collision for `" + bundle_basename + "` between `" + previous_source + "` and `" + bundle_path + "`")
        destination_sources[bundle_basename] = bundle_path
        source_files = bundle.get("files") or [bundle_path]
        # Empty `bundle_dir` puts the bundle directly under the build root so
        # `Bundle.module` from a command-line tool finds it next to the
        # executable; `apple_application` passes its `.app` bundle path.
        embedded_relative_path = (bundle_dir + "/" + bundle_basename) if bundle_dir else bundle_basename
        embedded_path = ctx["build_dir"] + "/" + embedded_relative_path
        embedded_stamp = declare_output(embedded_relative_path + "/" + (bundle.get("signature") or "_CodeSignature/CodeResources"))
        copy_path(
            bundle_path,
            embedded_path,
            kind = "tree",
            inputs = source_files,
            identifier = identifier_prefix + "_copy_" + bundle_basename,
            source_files = _action_source_files([bundle_path]),
        )
        embedded_paths.append(embedded_path)
        embedded_stamps.append(embedded_stamp)
        embedded_files.extend([embedded_path, embedded_stamp])

    for embedded_path, embedded_stamp in zip(embedded_paths, embedded_stamps):
        run_action(
            display_name = "Sign resource bundle · " + ctx["label"]["name"],
            source_files = _action_source_files([embedded_path]),
            argv = _apple_codesign_argv(codesign, embedded_path),
            inputs = [embedded_path] + _apple_sdk_inputs(),
            outputs = [embedded_path, embedded_stamp],
            env = codesign["env"], requires_toolchain = _apple_requires(codesign),
            toolchain_identity = codesign["identity"],
            depends_on_prior_actions = False,
            identifier = identifier_prefix + "_sign_" + _basename(embedded_path),
        )
    return {
        "paths": embedded_paths,
        "stamps": embedded_stamps,
        "files": embedded_files,
    }

def _apple_remove_undeclared_bundle_entries(ctx, bundle_path, declared, identifier_prefix):
    """Remove entries an earlier build left in `bundle_path` that this build does not declare.

    Signing seals every file in a bundle, so a leftover would be sealed into
    the signature and into its cached result. `declared` lists the bundle's
    files and directory outputs; whole directories that hold nothing declared
    are removed rather than emptied.
    """
    covered = {path: True for path in declared}
    ancestors = {}
    for path in declared:
        parent = _parent_dir(path)
        for _ in range(64):
            if not parent.startswith(bundle_path + "/"):
                break
            ancestors[parent] = True
            parent = _parent_dir(parent)
    root = workspace_root() + "/"
    frontier = [bundle_path]
    for _ in range(64):
        next_frontier = []
        for directory in frontier:
            for name in host_read_dir(root + directory):
                entry = directory + "/" + name
                if entry in covered:
                    continue
                if entry in ancestors:
                    next_frontier.append(entry)
                    continue
                prepare_path(entry, kind = "remove", identifier = identifier_prefix + ":" + entry, display_name = "Remove stale bundle entry · " + name)
        frontier = next_frontier
        if not frontier:
            break

def _apple_embed_application_bundles(ctx, deps, destination_dir, kind):
    outputs = []
    destinations = {}
    for dep in deps:
        source = dep["app_path"]
        destination = destination_dir + "/" + _basename(source)
        if destination in destinations:
            if destinations[destination] != source:
                fail(ctx["label"]["id"] + ": " + kind + " bundle collision for `" + _basename(source) + "`")
            continue
        destinations[destination] = source
        output = declare_output(destination)
        copy_path(
            source,
            output,
            kind = "tree",
            inputs = dep.get("app_files") or [source],
            identifier = "apple_application_embed_" + kind + "_" + _basename(source),
            source_files = _action_source_files([source]),
        )
        outputs.append(output)
    return outputs

def shell_quote_for_action(path):
    # Single-quote the path and escape any embedded single quotes by
    # closing, escaping with double-quoted apostrophe, and reopening.
    escaped = path.replace("'", "'\"'\"'")
    return "'" + escaped + "'"

def _apple_application_run_script(label_id, platform, sdk_variant, xcrun, app_path, bundle_id, run_dir, run_record, run_log, visible, minimum_os = "", device_type = "", os_version = ""):
    target_json = _json_literal(label_id)
    platform_json = _json_literal(platform)
    bundle_json = _json_literal(bundle_id)
    app_json = _json_literal(app_path)
    if platform == "macos" or platform == "macosx":
        record_json = '{"schema":"struo.run.v1","target":' + target_json + ',"kind":"apple_application","status":"launched","platform":' + platform_json + ',"bundle_id":' + bundle_json + ',"app_path":' + app_json + '}'
        command = """/usr/bin/open -n {app} >> {log} 2>&1
printf '%s\\n' {record_json} > {record}
""".format(
            app = _shell_literal(app_path),
            log = _shell_literal(run_log),
            record_json = _shell_literal(record_json),
            record = _shell_literal(run_record),
        )
    elif platform == "ios" and sdk_variant == "simulator":
        record_prefix = '{"schema":"struo.run.v1","target":' + target_json + ',"kind":"apple_application","status":"launched","platform":' + platform_json + ',"sdk_variant":"simulator","bundle_id":' + bundle_json + ',"app_path":' + app_json + ',"simulator_id":"'
        record_suffix = '"}'
        visible_command = """/usr/bin/open -a Simulator --args -CurrentDeviceUDID "$simulator_id" >> {log} 2>&1 || true
""".format(log = _shell_literal(run_log)) if visible else ""
        command = _apple_simulator_run_selection_script(xcrun, platform, minimum_os, device_type, os_version) + """
{xcrun} simctl boot "$simulator_id" >> {log} 2>&1 || true
{visible_command}{xcrun} simctl bootstatus "$simulator_id" -b >> {log} 2>&1
{xcrun} simctl install "$simulator_id" {app} >> {log} 2>&1
{xcrun} simctl launch "$simulator_id" {bundle_id} >> {log} 2>&1
printf '%s%s%s\\n' {record_prefix} "$simulator_id" {record_suffix} > {record}
""".format(
            xcrun = _shell_literal(xcrun),
            log = _shell_literal(run_log),
            visible_command = visible_command,
            app = _shell_literal(app_path),
            bundle_id = _shell_literal(bundle_id),
            record_prefix = _shell_literal(record_prefix),
            record_suffix = _shell_literal(record_suffix),
            record = _shell_literal(run_record),
        )
    else:
        fail(label_id + ": apple_application run supports macos and ios simulator targets")
    return """set -eu
: > {log}
{command}
""".format(
        log = _shell_literal(run_log),
        command = command,
    )

def _apple_swift_module_name(name):
    # Turn a product name into a valid Swift module identifier the way Xcode's
    # `c99extidentifier` transform does: non-identifier characters become
    # underscores, and a leading digit is prefixed with an underscore.
    out = ""
    for ch in (name or "").elems():
        if (ch >= "a" and ch <= "z") or (ch >= "A" and ch <= "Z") or (ch >= "0" and ch <= "9") or ch == "_":
            out += ch
        else:
            out += "_"
    if out and out[0] >= "0" and out[0] <= "9":
        out = "_" + out
    return out or "Module"

def _apple_link_leaf_path(absolute):
    parent = host_path_canonicalize(_parent_dir(absolute) or "/")
    return parent.rstrip("/") + "/" + _basename(absolute)

def _apple_link_tokens(options):
    tokens = []
    forwarded = False
    for option in options:
        if forwarded or option != "-Xlinker":
            tokens.append((option, forwarded))
            forwarded = False
        else:
            forwarded = True
    return tokens

def _apple_link_option_inputs(options, driver_flags = [], driver_flags_first = False):
    inputs = []
    root = workspace_root().rstrip("/") + "/"
    file_operands = ["-alias_list", "-bundle_loader", "-exported_symbols_list", "-filelist", "-force_load", "-order_file", "-unexported_symbols_list", "-weak_library"]
    link_tokens = _apple_link_tokens(options)
    operand_until = 0
    for index, (option, forwarded) in enumerate(link_tokens):
        if index < operand_until:
            continue
        arity = 1 if option in file_operands else _APPLE_FORWARDED_LINK_OPTION_ARITY.get(option, _APPLE_LINK_OPTION_ARITY.get(option, 0))
        operand_until = index + 1 + arity
        file_offset = 1 if option in file_operands else (3 if option == "-sectcreate" else 0)
        if file_offset and index + file_offset < len(link_tokens):
            path = link_tokens[index + file_offset][0]
            if option == "-filelist":
                path = path.split(",")[0]
        elif not arity and option.endswith((".a", ".dylib", ".o")):
            path = option
        else:
            continue
        if path.startswith(root):
            path = path[len(root):]
        if not path.startswith(("-", "/")):
            inputs.append(path)
    search_dirs = []
    forwarded_search_dirs = []
    libraries = []
    dylibs_first = False
    next_option = ""
    next_forwarded = False
    skip = 0
    driver_tokens = _apple_link_tokens(driver_flags)
    for option, forwarded in (driver_tokens + link_tokens if driver_flags_first else link_tokens + driver_tokens):
        if next_option:
            if next_option == "-L":
                (forwarded_search_dirs if next_forwarded else search_dirs).append(option)
            else:
                libraries.append((option, False))
            next_option = ""
            continue
        elif skip:
            skip -= 1
        elif option in ["-L", "-l"]:
            next_option = option
            next_forwarded = forwarded
        elif option in ["-search_paths_first", "-search_dylibs_first"]:
            dylibs_first = option == "-search_dylibs_first"
        elif option.startswith("-L"):
            (forwarded_search_dirs if forwarded else search_dirs).append(option[2:])
        elif option.startswith("-l") and not option.startswith("-lazy_") and option != "-load_hidden" and (forwarded or option != "-lto_library"):
            libraries.append((option[2:], False))
        elif option.startswith(("-weak-l", "-needed-l", "-hidden-l", "-reexport-l", "-upward-l")):
            prefix, name = option.split("-l", 1)
            libraries.append((name, prefix in ["-reexport", "-upward"]))
        else:
            arity = _APPLE_FORWARDED_LINK_OPTION_ARITY if forwarded else _APPLE_LINK_OPTION_ARITY
            skip = arity.get(option) or 0

    # The Swift and Clang drivers emit their own -L options before -Xlinker arguments.
    search_dirs.extend(forwarded_search_dirs)
    # ld normally checks dylibs and then archives within each directory.
    # Probe individual candidates in that order so a shadowed library is not
    # an input, but the appearance of a higher-priority candidate is observed.
    for library, dylibs_only in _unique(libraries):
        dylibs = ["lib" + library + suffix for suffix in [".tbd", ".dylib", ".so"]]
        archives = [] if dylibs_only else ["lib" + library + ".a"]
        if library.endswith(".o"):
            candidates = [directory + "/" + library for directory in search_dirs]
        elif dylibs_first:
            candidates = [directory + "/" + name for names in [dylibs[:2], dylibs[2:], archives] for directory in search_dirs for name in names]
        else:
            candidates = [directory + "/" + name for directory in search_dirs for name in dylibs + archives]
        for candidate in candidates:
            absolute = _apple_workspace_absolute(candidate)
            if host_file_exists(absolute):
                lexical = _apple_workspace_relative(_apple_normalize_absolute_path(absolute))
                path = _apple_workspace_relative(_apple_link_leaf_path(absolute)) if ".." in absolute.split("/") else lexical
                if not lexical.startswith("/") or not path.startswith("/"):
                    resolved = _apple_workspace_relative(host_path_canonicalize(absolute))
                    if path.startswith("/") or resolved.startswith("/"):
                        fail("Link library `" + path + "` resolves outside the workspace; put the archive in the workspace to track it as a link input")
                    inputs.append(resolved)
                    # Include every leaf symlink the linker follows,
                    # not just the first one and the final file.
                    for _ in range(40):
                        if path == resolved:
                            break
                        link = host_symlink_target(_apple_workspace_absolute(path))
                        inputs.append(path)
                        if not link:
                            break
                        target = link if link.startswith("/") else _apple_workspace_absolute(_parent_dir(path) or ".") + "/" + link
                        path = _apple_workspace_relative(_apple_link_leaf_path(target))
                        if path.startswith("/"):
                            fail("Link library symlink leaves the workspace; use a relative link inside the workspace")
                break
    return _unique(inputs)

def _apple_compilable_sources(outputs):
    return _filter_swift_sources(outputs) + _filter_objc_sources(outputs) + _filter_c_sources(outputs) + _filter_cxx_sources(outputs) + _filter_assembly_sources(outputs)

def _apple_run_prebuild_actions(ctx, attrs):
    if ctx.get("verb") == "run":
        return []
    if attrs.get("prebuild_actions") or attrs.get("prepackage_actions") or attrs.get("postbuild_actions"):
        _apple_script_dependency_products(ctx)
    outputs = _apple_run_build_actions(ctx, attrs.get("prebuild_actions") or [], "prebuild_action")
    return _apple_compilable_sources(outputs) + _filter_by_extensions(outputs, [".h", ".hh", ".hpp", ".hxx", ".inc", ".inl", ".ipp", ".tpp", ".def"])

def _apple_run_postbuild_actions(ctx, attrs, product_inputs, product_root = ""):
    return _apple_run_build_actions(ctx, attrs.get("postbuild_actions") or [], "postbuild_action", product_inputs, product_root)

def _apple_run_prepackage_actions(ctx, attrs, product_inputs, product_root = ""):
    return _apple_run_build_actions(ctx, attrs.get("prepackage_actions") or [], "prepackage_action", product_inputs, product_root)

def _apple_script_host_tool_runtime(ctx, inputs, include_default = False):
    files = []
    for tool in (ctx.get("deps_by_role") or {}).get("build_tools") or []:
        source = tool["executable_path"]
        source_dir = _parent_dir(source) + "/"
        paths = inputs + ([ctx["build_dir"] + "/" + _basename(source)] if include_default else [])
        for path in paths:
            if path.startswith(ctx["build_dir"] + "/") and _basename(path) == _basename(source):
                for bundle in tool.get("executable_runtime_bundles") or []:
                    files.append((bundle, _parent_dir(path) + "/" + bundle[len(source_dir):]))
    return files

def _apple_script_dependency_products(ctx):
    destinations = {}
    declared_inputs = []
    for key in ["prebuild_actions", "prepackage_actions", "postbuild_actions"]:
        for encoded in (ctx.get("attr") or {}).get(key) or []:
            action = _apple_reconcile_build_action(ctx, json_decode(encoded))
            declared_inputs.extend(action.get("inputs") or [])
    deps = ctx.get("deps") or []
    products = deps + ((ctx.get("deps_by_role") or {}).get("build_tools") or [])
    products.extend([{"framework_path": bundle["path"], "framework_files": bundle.get("files") or []} for bundle in _apple_collect_runtime_framework_bundles(deps)])
    for dep in products:
        for key, files_key, tree in [("app_path", "app_files", True), ("app_executable", "app_files", False), ("framework_path", "framework_files", True), ("archive", "", False), ("executable_path", "executable_files", False)]:
            source = dep.get(key)
            if not source:
                continue
            product_destinations = [ctx["build_dir"] + "/" + _basename(source)]
            product_destinations.extend([path for path in declared_inputs if path.startswith(ctx["build_dir"] + "/") and _basename(path) == _basename(source)])
            for destination in _unique(product_destinations):
                if destinations.get(destination) == source:
                    continue
                if destination in destinations:
                    fail(ctx["label"]["id"] + ": script build-products collision at `" + destination + "`")
                destinations[destination] = source
                copy_path(source, destination, kind = "tree" if tree else "file", inputs = dep.get(files_key) or [source], identifier = "script_product:" + destination, source_files = _action_source_files([source]))
    for source, destination in _apple_script_host_tool_runtime(ctx, declared_inputs, include_default = True):
        if destinations.get(destination) == source:
            continue
        if destination in destinations:
            fail(ctx["label"]["id"] + ": script build-products collision at `" + destination + "`")
        destinations[destination] = source
        copy_path(source, destination, kind = "tree", identifier = "script_product:" + destination, source_files = _action_source_files([source]))

def _apple_rebase_build_paths(paths, old, new):
    return [new + path[len(old):] if path == old or path.startswith(old + "/") else path for path in paths]

def _apple_reconcile_build_action(ctx, action):
    declared_dir = action.get("build_dir")
    if not declared_dir or declared_dir == ctx["build_dir"]:
        return action
    mapped = dict(action)
    for key in ["inputs", "outputs"]:
        mapped[key] = _apple_rebase_build_paths(action.get(key) or [], declared_dir, ctx["build_dir"])
    if action.get("resolved_file_lists"):
        mapped["resolved_file_lists"] = {
            key: _apple_rebase_build_paths(paths, declared_dir, ctx["build_dir"])
            for key, paths in action["resolved_file_lists"].items()
        }
    env = action.get("env") or {}
    for root in [workspace_root(), execution_path("")]:
        env = {key: _apple_rebase_build_value(value, root + "/" + declared_dir, root + "/" + ctx["build_dir"]) for key, value in env.items()}
    mapped["env"] = env
    return mapped

def _apple_script_output_path(ctx, path):
    attrs = ctx.get("attr") or {}
    for key in ["prebuild_actions", "prepackage_actions", "postbuild_actions"]:
        for encoded in attrs.get(key) or []:
            old_root = json_decode(encoded).get("build_dir")
            if old_root and (path == old_root or path.startswith(old_root + "/")):
                return ctx["build_dir"] + path[len(old_root):]
    return path

def _apple_rebase_build_value(value, old_root, new_root):
    parts = value.split(old_root)
    result = parts[0]
    for part in parts[1:]:
        boundary = not part or part[0] in ["/", ":", " ", "\t", "\n", "\"", "'"]
        result += (new_root if boundary else old_root) + part
    return result

# Keep checkout paths out of the cached input. Only the running script knows
# its execution root, and the project may choose a non-POSIX interpreter.
_APPLE_SCRIPT_FILE_LISTS = """
root = ARGV.shift.b
keys = ARGV.shift(ARGV.shift.to_i)
tools = ARGV.shift(ARGV.shift.to_i)
created = []
begin
  keys.each do |key|
    template = ENV.fetch(key)
    output = template + ".#{$$}.#{rand(2**64)}.xcfilelist"
    File.open(output, 'wbx', 0600) do |file|
      created << output
      File.foreach(template, mode: 'rb') do |line|
        path = line.start_with?('@') ? tools.fetch(Integer(line[1..-1])) : line[1..-1].chomp
        file.puts(path.start_with?('/') ? path : File.join(root, path))
      end
    end
    ENV[key] = output
  end
  system(*ARGV)
  exit($?.exitstatus || 128 + $?.termsig)
ensure
  created.each { |path| File.unlink(path) if File.exist?(path) }
end
"""

def _apple_run_build_actions(ctx, actions, identifier_prefix, product_inputs = [], product_root = ""):
    generated_sources = []
    for encoded in actions:
        action = _apple_reconcile_build_action(ctx, json_decode(encoded))
        if action.get("missing_file_lists"):
            fail(ctx["label"]["id"] + ": Xcode script file list does not exist: " + ", ".join(action["missing_file_lists"]))
        if action.get("unresolved_file_lists"):
            fail(ctx["label"]["id"] + ": script file lists contain unresolved build settings: " + ", ".join(action["unresolved_file_lists"]) + ". Prepare the project's dependencies and build settings before building.")
        if action.get("unresolved_paths"):
            fail(ctx["label"]["id"] + ": script inputs or outputs contain unresolved build settings: " + ", ".join(action["unresolved_paths"]) + ". Prepare the project's build settings before building.")
        contents = action.get("contents")
        if contents != None:
            for output in action.get("outputs") or []:
                write_path(output, contents)
                if output.endswith(".swift") or output.endswith(".m") or output.endswith(".mm") or output.endswith(".c") or output.endswith(".cc") or output.endswith(".cpp") or output.endswith(".h"):
                    generated_sources.append(output)
            continue
        argv = action.get("argv") or []
        action_env = action.get("env") or {}
        identity = None
        resolved_tool = None
        if not argv and action.get("tool") == "momc":
            momc = _resolve_momc(ctx["attr"].get("xcode_developer_dir") or "")
            argv = [momc["path"]] + (action.get("args") or [])
            action_env = dict(momc["env"])
            action_env.update(action.get("env") or {})
            identity = momc["identity"]
            resolved_tool = momc
        if not argv and action.get("tool") == "intentbuilderc":
            intentbuilderc = _resolve_intentbuilderc(ctx["attr"].get("xcode_developer_dir") or "")
            argv = [intentbuilderc["path"]] + (action.get("args") or [])
            action_env = dict(intentbuilderc["env"])
            action_env.update(action.get("env") or {})
            identity = intentbuilderc["identity"]
            resolved_tool = intentbuilderc
        if not argv and action.get("tool") == "xcstringstool":
            xcstringstool = _resolve_xcstringstool(ctx["attr"].get("xcode_developer_dir") or "")
            argv = [xcstringstool["path"]] + (action.get("args") or [])
            action_env = dict(xcstringstool["env"])
            action_env.update(action.get("env") or {})
            identity = xcstringstool["identity"]
            resolved_tool = xcstringstool
        if not argv:
            shell = action.get("shell") or host_which("sh")
            if "/" not in shell:
                shell = host_which(shell)
            argv = [shell, "-c", action.get("script") or ""]
            identity = "struo.apple.prebuild.shell.v1\0" + shell + "\0" + host_file_sha256(shell)
        cacheable = action.get("cacheable") == True
        outputs = action.get("outputs") or []
        inputs = _unique((action.get("inputs") or []) + product_inputs)
        lists = action.get("resolved_file_lists")
        artifact_inputs = _artifact_tool_inputs(ctx, action.get("artifact_tools"), action_env, [argv[0]] if lists else [])
        if lists:
            prefix = ctx["build_dir"] + "/Intermediates/" + content_sha256(action["id"]) + "-"
            # Only command arguments, not literal file contents, resolve SDK paths.
            tools = {}
            for key, entries in lists.items():
                lines = []
                for entry in entries:
                    if _apple_is_toolchain_text(entry):
                        if entry not in tools:
                            tools[entry] = len(tools)
                        lines.append("@" + str(tools[entry]) + "\n")
                    else:
                        lines.append("=" + entry + "\n")
                path = prefix + key
                write_path(path, "".join(lines))
                inputs.append(path)
                action_env[key] = execution_path(path)
            facts = _apple_xcode_facts()
            worker = _apple_execution_toolchain()
            ruby = "/usr/bin/ruby" if facts or worker or host_os() == "macos" else host_which("ruby")
            ruby_identity = facts["evidence"]["_installation"] if facts else (_apple_worker_identity() if worker else host_file_sha256(ruby))
            identity += "\0" + ruby + "\0" + ruby_identity
            argv = [ruby, "--disable=rubyopt,gems", "-e", _APPLE_SCRIPT_FILE_LISTS, "--", execution_path(""), str(len(lists))] + lists.keys() + [str(len(tools))] + tools.keys() + argv
        requires_toolchain = _apple_requires(resolved_tool) or _apple_requires_text(argv, action_env)
        if requires_toolchain:
            # The toolchain guard sets these from the instance.
            action_env = {name: value for name, value in action_env.items() if name not in ["DEVELOPER_DIR", "TOOLCHAINS"]}
        inputs = _unique(inputs + [destination for _, destination in _apple_script_host_tool_runtime(ctx, inputs)])
        inputs = _unique(inputs + artifact_inputs)
        # Untracked scripts may edit a product in place. Publish its new bytes
        # so signing and downstream targets cannot restore the pre-script copy.
        if not cacheable:
            outputs = _unique(outputs + product_inputs + ([product_root] if product_root else []))
            if product_root:
                outputs = [path for path in outputs if not path.startswith(product_root + "/")]
        # Xcode treats declared outputs as hints, so a phase may skip one, for
        # example a fixture copy that only runs in one configuration. Before
        # packaging, the product holds only inputs of this action, so capture
        # outputs inside it through the product tree, where a skipped output is
        # simply absent. Later phases keep exact outputs because restoring the
        # whole bundle would revert edits made after them.
        captures_product_tree = cacheable and identifier_prefix == "prepackage_action" and product_root and [path for path in outputs if path.startswith(product_root + "/")]
        if captures_product_tree:
            outputs = _unique([path for path in outputs if not path.startswith(product_root + "/")] + [product_root])
        output_dirs = _unique([
            _parent_dir(output)
            for output in outputs
            if _parent_dir(output)
        ])
        run_action(
            display_name = action.get("display_name") or action.get("name") or ("Run build script · " + (ctx["label"].get("name") or ctx["label"]["id"])),
            source_files = action.get("source_files") or _action_source_files(inputs),
            argv = argv,
            inputs = inputs,
            outputs = outputs,
            cwd = action.get("cwd") or None,
            env = action_env,
            requires_toolchain = requires_toolchain,
            cacheable = cacheable,
            inherit_parent_env = not artifact_inputs and (action.get("script") != None or not cacheable),
            sandbox = "copied-inputs" if cacheable and action.get("script") == None else "off",
            clean_paths = [product_root + "/_CodeSignature", product_root + "/Contents/_CodeSignature"] if product_root and not cacheable else [],
            create_dirs = _unique(output_dirs + [ctx["build_dir"], ctx["build_dir"] + "/Intermediates"]),
            toolchain_identity = identity or "",
            identifier = identifier_prefix + ":" + ctx["label"]["id"] + ":" + (action.get("id") or action.get("name") or "script"),
        )
        for output in action.get("outputs") or []:
            generated_sources.append(product_root if captures_product_tree and output.startswith(product_root + "/") else output)
        if product_root and not cacheable:
            generated_sources.append(product_root)
        product_inputs = _unique(product_inputs + outputs) if product_inputs else []
    return _unique(generated_sources)

def _apple_declared_source_paths(ctx):
    # `glob` cannot return a source that a preceding build phase creates. Keep
    # exact source paths so declared generators can materialize them first.
    out = _apple_build_tool_files(ctx)["sources"]
    for path in ctx["srcs"]:
        if "*" in path or "?" in path or "[" in path:
            continue
        if _filter_swift_sources([path]) or _filter_objc_sources([path]) or _filter_c_sources([path]) or _filter_cxx_sources([path]) or _filter_assembly_sources([path]):
            matches = glob([path])
            if matches:
                out.extend(matches)
                continue
            out.append(_apple_external_input(ctx, _apple_script_output_path(ctx, _package_relative(ctx, path))))
    # Framework dispatch and run analysis need the source languages before
    # (or without) scheduling the prebuild actions.
    outputs = _apple_resource_script_outputs(ctx, ctx.get("attr") or {}, ["prebuild_actions"])
    out.extend(_apple_compilable_sources(outputs))
    return _unique(out)

def _apple_external_input_name(path):
    return "/".join(["__parent__" if part == ".." else part for part in path.split("/")])

def _apple_external_input(ctx, path):
    # Actions only take workspace paths, so snapshot a resource that lives
    # outside the workspace into the build directory. Analysis reads the
    # original through `_apple_host_path`.
    if not path or not path.startswith("../"):
        return path
    absolute = workspace_root() + "/" + path
    if not host_path_exists(absolute):
        return path
    snapshot = declare_output("external-inputs/" + _apple_external_input_name(path))
    if _apple_is_directory(path):
        materialize_host_tree(absolute, snapshot, display_name = "Snapshot " + _basename(path))
    else:
        materialize_host_file(absolute, snapshot, display_name = "Snapshot " + _basename(path))
    return snapshot

def _apple_swift_output_mode(flags, implicit_map = False):
    batch = False
    allows_batch_map = True
    whole_module = False
    thread_count = "0"
    skip = 0
    for index, flag in enumerate(flags):
        if skip:
            skip -= 1
        elif flag == "--":
            if implicit_map:
                return ""
            allows_batch_map = False
            break
        elif flag.startswith("-output-file-map=") or flag in ["-output-file-map", "-save-temps", "-index-file"]:
            if implicit_map:
                return ""
            allows_batch_map = False
            skip = 1 if flag == "-output-file-map" else 0
        elif flag in ["-enable-batch-mode", "-disable-batch-mode"]:
            batch = flag == "-enable-batch-mode"
        elif flag in ["-wmo", "-whole-module-optimization", "-force-single-frontend-invocation", "-Owholemodule", "-no-whole-module-optimization"]:
            whole_module = flag != "-no-whole-module-optimization"
        elif flag == "-num-threads" and index + 1 < len(flags):
            thread_count = flags[index + 1]
            skip = 1
        elif flag.startswith("-num-threads="):
            thread_count = flag[len("-num-threads="):]
        elif flag in _APPLE_SWIFT_DRIVER_ONE_OPERAND or flag in ["-j", "-weak_framework"]:
            skip = 1
        elif flag == "-scanner-prefix-map-paths":
            skip = 2
    if whole_module and thread_count == "0":
        return "single-object"
    return "batch" if allows_batch_map and batch and not whole_module else "per-source"

def _apple_swift_emits_single_object(flags):
    return _apple_swift_output_mode(flags) == "single-object"

def _apple_swift_response_arg(flags, index, working_directory):
    flag = flags[index]
    if not flag.startswith("@"):
        return False
    # Swift expands existing response files before consuming even -Xlinker
    # operands, but leaves unmatched Darwin install-name tokens intact.
    if (
        index >= 3 and flags[index - 3] == "-Xlinker" and
        flags[index - 2] in ["-rpath", "-install_name"] and flags[index - 1] == "-Xlinker" and
        (flag.startswith("@loader_path/") or flag.startswith("@executable_path/") or flag.startswith("@rpath/"))
    ):
        return host_file_exists(_apple_normalize_absolute_path(_apple_workspace_absolute(working_directory).rstrip("/") + "/" + flag[1:]))
    return True

def _apple_swift_link_has_response_file(flags, working_directory = "."):
    for index in range(len(flags)):
        if _apple_swift_response_arg(flags, index, working_directory):
            return True
    return False

def _apple_swift_package_jobs(source_count):
    # Keep the driver command independent of host capacity for shared cache hits.
    return max(1, min(8, (source_count + 9) // 10))

def _apple_swift_needs_batch_map(flags):
    return _apple_swift_output_mode(flags) == "batch"

def _apple_swift_module_only_flags():
    # WMO makes the driver plan one module-only frontend, not per-file jobs.
    # Match the driver's separate emit-module job's body-skipping policy.
    return [
        "-whole-module-optimization", "-j1",
        "-Xfrontend", "-experimental-skip-non-inlinable-function-bodies-without-types",
    ]

def _apple_swift_without_batch_mode(flags):
    out = []
    skip = 0
    for flag in flags:
        if skip:
            skip -= 1
        elif flag == "-enable-batch-mode":
            continue
        elif flag in _APPLE_SWIFT_DRIVER_ONE_OPERAND or flag == "-j":
            skip = 1
        elif flag == "-scanner-prefix-map-paths":
            skip = 2
        out.append(flag)
    return out

def _apple_swift_link_uses_batch(flags, swift_srcs, output_mode = None):
    return (
        _apple_execution_os() == "macos" and
        bool(swift_srcs) and
        (output_mode == "batch" if output_mode != None else _apple_swift_needs_batch_map(flags)) and
        not _apple_swift_link_has_response_file(flags)
    )

def _apple_swift_can_split_framework(flags):
    skip = False
    for i, flag in enumerate(flags):
        if skip:
            skip = False
            continue
        option = flag.split("=", 1)[0]
        # A module-only WMO job must not inherit codegen threading or extra
        # optimization-record outputs. Keep that invocation combined instead.
        codegen_option = flags[i + 1].split("=", 1)[0] if flag == "-Xfrontend" and i + 1 < len(flags) else option
        if codegen_option == "-num-threads" or codegen_option.startswith("-save-optimization-record"):
            return False
        if option.startswith("-emit-") or option in ["-o", "-c", "-S", "-typecheck", "-incremental", "-lto", "-embed-bitcode", "-embed-bitcode-marker", "-driver-use-frontend-path", "-output-file-map", "-save-temps", "-index-file", "--"]:
            return False
        skip = flag in _APPLE_SWIFT_DRIVER_ONE_OPERAND or flag == "-j"
    return True

def _apple_swift_can_split_linkopts(flags):
    skip = False
    for flag in flags:
        if skip:
            skip = False
        elif flag in ["-Xlinker", "-framework", "-L", "-l"]:
            skip = True
        elif flag in ["-profile-generate", "-profile-coverage-mapping"]:
            continue
        elif flag.startswith("-L") or (not flag.startswith("-") and flag.endswith((".a", ".o", ".dylib"))):
            continue
        else:
            return False
    return not skip

def _apple_small_framework_driver_link_flags(flags):
    # Only split flags with known phase behavior and no extra file inputs or outputs.
    link_flags = []
    skip = False
    for i, flag in enumerate(flags):
        if skip:
            skip = False
        elif flag in _APPLE_SWIFT_DEBUG_LEVELS or flag in ["-Onone", "-O", "-Osize", "-Ounchecked", "-application-extension", "-profile-generate", "-profile-coverage-mapping"]:
            link_flags.append(flag)
        elif flag in ["-D", "-j", "-swift-version", "-package-name", "-default-isolation", "-enable-upcoming-feature", "-enable-experimental-feature", "-driver-batch-count", "-driver-batch-size-limit", "-driver-batch-seed"]:
            if i + 1 == len(flags) or flags[i + 1].startswith(("-", "@")):
                return None
            skip = True
        elif flag == "-Xfrontend":
            if i + 1 == len(flags) or flags[i + 1] not in _APPLE_SWIFT_DEBUG_LEVELS:
                return None
            skip = True
        elif flag in ["-enable-batch-mode", "-disable-batch-mode", "-enable-bare-slash-regex", "-warnings-as-errors", "-suppress-warnings", "-enable-testing", "-strict-concurrency=targeted", "-strict-concurrency=complete", "-strict-concurrency=minimal"] or flag.startswith("-D"):
            continue
        elif flag.startswith("-j") and flag[2:] and all([digit in "0123456789" for digit in flag[2:].elems()]):
            continue
        else:
            return None
    return link_flags

def _apple_incremental_objects(sources, objects, flags):
    # Reuse the split driver's allowlist: unknown flags can add inputs or outputs.
    if local_execution_state_enabled() and "-Onone" in flags and _apple_small_framework_driver_link_flags(flags) != None:
        return (sources, objects)
    return None

def _apple_small_framework_link_instrumentation(flags):
    instrumentation = []
    skip = False
    for i, flag in enumerate(flags):
        if skip:
            skip = False
        elif flag in ["-Xlinker", "-framework", "-L", "-l"]:
            if i + 1 == len(flags) or flags[i + 1] == "" or (flag == "-Xlinker" and flags[i + 1] in ["-filelist", "-dylib_file"]):
                return None
            skip = True
        elif flag in ["-profile-generate", "-profile-coverage-mapping"]:
            instrumentation.append(flag)
        elif flag.split("=", 1)[0] in _APPLE_SWIFT_DRIVER_ONE_OPERAND or flag.startswith(("-ld-path", "-link-objc-runtime", "-load", "-lazy", "-lto")):
            return None
        elif flag.startswith(("-L", "-l")):
            continue
        elif not flag.startswith("-") and flag.endswith((".a", ".o", ".dylib")):
            continue
        else:
            return None
    return instrumentation

def _apple_swift_link_batch_object_dir(argv, inputs, swift_srcs, debug = False, insert_before_response = None):
    # Keep batch jobs on stable paths and retain the objects referenced by the
    # debug map. Track the directory as a unit for either objects or bitcode.
    swift_object_dir = declare_output("Objects/Swift")
    swift_object_map = {src: {
        "object": swift_object_dir + "/" + str(index) + ".o",
        "llvm-bc": swift_object_dir + "/" + str(index) + ".bc",
    } for index, src in enumerate(swift_srcs)}
    if debug:
        # A combined whole-module invocation can select the empty source key.
        swift_object_map[""] = {
            "object": swift_object_dir + "/Module.o",
            "llvm-bc": swift_object_dir + "/Module.bc",
        }
    output_file_map = declare_output("Objects/output-file-map.json")
    write_path(output_file_map, _json_encode(swift_object_map))
    if insert_before_response == None:
        argv.extend(["-output-file-map", output_file_map])
    else:
        # An output map authored inside a response file takes precedence.
        argv.insert(insert_before_response, output_file_map)
        argv.insert(insert_before_response, "-output-file-map")
    inputs.append(output_file_map)
    return swift_object_dir

def _apple_swift_link_flags(flags, batch = False):
    # The linking driver already injects these archives. Object autolinks
    # would load them a second time when the target uses -all_load.
    return (flags if batch else [flag for flag in flags if flag != "-enable-batch-mode"]) + [
        "-disable-autolinking-runtime-compatibility",
        "-disable-autolinking-runtime-compatibility-concurrency",
        "-disable-autolinking-runtime-compatibility-dynamic-replacements",
    ]

def _apple_application_impl(ctx):
    attrs = _resolve_attrs(ctx, ctx["attr"], ctx["label"]["id"], ["product_name"])
    platform = attrs["platform"]
    bundle_id = attrs["bundle_id"]
    minimum_os = attrs.get("minimum_os") or "13.0"
    target_sdk_version = attrs.get("target_sdk_version") or minimum_os
    sdk_variant = attrs.get("sdk_variant") or "simulator"
    signing = _apple_signing(ctx, attrs, platform, sdk_variant)
    xcode_developer_dir = attrs.get("xcode_developer_dir") or ""
    system_extension = attrs.get("system_extension") or False
    product_name = attrs.get("product_name") or (bundle_id if system_extension else ctx["label"]["name"])
    if system_extension and product_name != bundle_id:
        fail(ctx["label"]["id"] + ": a macOS system extension product_name must match its bundle_id")
    # The Swift module name must be a valid identifier, while the product name
    # can contain spaces (a bundle displayed as "Ice Cubes" has module name
    # "Ice_Cubes"), so derive the module name separately.
    module_name = _apple_swift_module_name(attrs.get("module_name") or product_name)
    families = attrs.get("families") or [_APPLE_DEFAULT_FAMILY.get(platform) or "iphone"]
    sdk_frameworks_attr = attrs.get("sdk_frameworks") or []
    weak_sdk_frameworks = attrs.get("weak_sdk_frameworks") or []
    sdk_dylibs_attr = attrs.get("sdk_dylibs") or []
    linkopts = attrs.get("linkopts") or []
    defines = attrs.get("defines") or []
    swift_defines = _unique(defines + (attrs.get("swift_defines") or []))
    clang_defines = _unique(defines + (attrs.get("clang_defines") or []))
    swift_flags = _apple_xcode_compiler_flags(ctx, attrs, "swift_flags")
    resources = attrs.get("resources") or []
    structured_resources = attrs.get("structured_resources") or []
    bridging_header = attrs.get("bridging_header") or ""
    prefix_header = attrs.get("prefix_header") or ""
    entitlements = attrs.get("entitlements") or ""
    entitlements_substitutions = attrs.get("entitlements_substitutions") or {}
    info_plist_template = attrs.get("info_plist") or ""
    info_plist_substitutions = attrs.get("info_plist_substitutions") or {}
    info_plist_entries = attrs.get("info_plist_entries") or {}
    build_version = attrs.get("build_version")
    short_version_string = attrs.get("short_version_string")
    development_team = attrs.get("development_team") or ""
    private_header_dirs = []
    for header_dir in (attrs.get("exported_header_dirs") or []) + (attrs.get("private_header_dirs") or []):
        resolved_header_dir = _package_relative(ctx, header_dir)
        absolute_header_dir = resolved_header_dir if resolved_header_dir.startswith("/") else workspace_root() + "/" + resolved_header_dir
        if resolved_header_dir and host_path_exists(absolute_header_dir) and resolved_header_dir not in private_header_dirs:
            private_header_dirs.append(resolved_header_dir)
    private_header_files, _ = _apple_private_header_inputs(ctx, attrs, private_header_dirs)
    project_quote_map, project_header_inputs = _apple_project_quote_map(ctx, attrs)
    swift_quote_map = "" if attrs.get("project_quote_headers_clang_only") else project_quote_map
    private_header_dirs = [_apple_compile_header_dir(ctx, header_dir) for header_dir in private_header_dirs]
    application_extension = attrs.get("application_extension") or False
    if system_extension and (application_extension or platform not in ["macos", "macosx"]):
        fail(ctx["label"]["id"] + ": system_extension requires macOS and cannot be combined with application_extension")
    enable_testing = attrs.get("enable_testing") or False
    if enable_testing:
        swift_flags = list(swift_flags) + ["-enable-testing"]

    is_macos = platform in ["macos", "macosx"]
    app_dir = product_name + (".systemextension" if system_extension else (".appex" if application_extension else ".app"))
    package_type = "SYSX" if system_extension else ("XPC!" if application_extension else "APPL")
    app_path = ctx["build_dir"] + "/" + app_dir
    contents_dir = app_dir + "/Contents" if is_macos else app_dir
    resources_dir = contents_dir + "/Resources" if is_macos else app_dir
    executable_dir = contents_dir + "/MacOS" if is_macos else app_dir
    # Legacy flat products leave unsealed files beside the native Contents tree.
    if is_macos and ctx["verb"] != "run" and host_path_exists(_apple_workspace_absolute(app_path + "/Info.plist")):
        prepare_path(app_path, kind = "remove", identifier = "apple_application_remove_flat_bundle_" + product_name)

    generated_srcs = _apple_run_prebuild_actions(ctx, attrs)
    all_srcs = _unique(glob(ctx["srcs"]) + _apple_declared_source_paths(ctx) + generated_srcs)
    swift_srcs = _filter_swift_sources(all_srcs)
    objc_srcs = _filter_objc_sources(all_srcs)
    c_srcs = _filter_c_sources(all_srcs)
    cxx_srcs = _filter_cxx_sources(all_srcs)
    assembly_srcs = _filter_assembly_sources(all_srcs)
    if not (swift_srcs or objc_srcs or c_srcs or cxx_srcs or assembly_srcs):
        fail("apple_application " + ctx["label"]["id"] + " has no compilable sources")
    private_header_files = _unique(private_header_files + _filter_by_extensions(generated_srcs, [".h", ".hh", ".hpp", ".hxx", ".inc", ".inl", ".ipp", ".tpp", ".def"]))
    native_swift = bool(swift_srcs) and attrs.get("_xcode_batch_swift_framework")
    can_split_swift = native_swift and _apple_swift_can_split_framework(swift_flags)
    native_output_mode = _apple_swift_output_mode(swift_flags) if native_swift else None
    native_batch = native_swift and _apple_swift_link_uses_batch(swift_flags, swift_srcs, native_output_mode)
    native_pipeline = can_split_swift and native_batch and not attrs.get("explicit_modules")
    has_clang_sources = bool(objc_srcs or c_srcs or cxx_srcs or assembly_srcs)

    # Asset catalogs: generate the type-safe `ImageResource`/`ColorResource`
    # accessors so sources that reference them compile, and compile the catalog
    # into the `Assets.car` the app loads at runtime. `actool` only emits the
    # Swift symbols when a compile pass runs, and only emits `Assets.car` when
    # the symbol pass is absent, so the two run as separate actions.
    asset_catalogs = [_apple_external_input(ctx, _apple_resource_path(ctx, catalog)) for catalog in (attrs.get("asset_catalogs") or [])]
    app_icon = attrs.get("app_icon") or ""
    accent_color = attrs.get("accent_color") or ""
    asset_car = ""
    car_partial_plist = ""
    if asset_catalogs:
        actool = _resolve_actool(xcode_developer_dir)
        actool_platform = _apple_actool_platform(platform, sdk_variant)
        if swift_srcs and attrs.get("asset_symbols") != False:
            asset_symbols = declare_output("GeneratedAssetSymbols.swift")
            # `actool` only writes the Swift symbols when a compile pass runs, so a
            # throwaway compile directory is supplied; it is not a declared output.
            symbol_argv = [actool["actool_path"]] + _apple_actool_paths(asset_catalogs) + [
                "--compile",
                execution_path(ctx["build_dir"] + "/AssetSymbolsCompile"),
                "--generate-swift-asset-symbols",
                execution_path(asset_symbols),
                "--platform",
                actool_platform,
                "--minimum-deployment-target",
                minimum_os,
                "--bundle-identifier",
                bundle_id,
            ]
            if attrs.get("asset_symbol_extensions") != None:
                symbol_argv += ["--generate-swift-asset-symbol-extensions", "YES" if attrs["asset_symbol_extensions"] else "NO"]
            run_action(
                display_name = "Generate asset symbols · " + ctx["label"]["name"],
                source_files = _action_source_files(asset_catalogs),
                argv = symbol_argv,
                inputs = asset_catalogs,
                outputs = [asset_symbols],
                create_dirs = [ctx["build_dir"] + "/AssetSymbolsCompile"],
                clean_paths = [ctx["build_dir"] + "/AssetSymbolsCompile"],
                env = actool["env"], requires_toolchain = _apple_requires(actool),
                toolchain_identity = actool["identity"],
                identifier = "apple_application_asset_symbols_" + product_name,
            )
            swift_srcs = swift_srcs + [asset_symbols]

        asset_car = declare_output(resources_dir + "/Assets.car")
        car_partial_plist = declare_output("assets-partial.plist")
        car_argv = [actool["actool_path"]] + _apple_actool_paths(asset_catalogs) + [
            "--compile",
            execution_path(ctx["build_dir"] + "/" + resources_dir),
            "--platform",
            actool_platform,
            "--minimum-deployment-target",
            minimum_os,
            "--output-partial-info-plist",
            execution_path(car_partial_plist),
        ]
        for device in _apple_actool_target_devices(platform, families):
            car_argv.extend(["--target-device", device])
        if app_icon:
            # Loose icon PNGs vary by platform and device and cannot be declared
            # ahead of time; the system reads the icon from `Assets.car`
            # through `CFBundleIconName`, so keep the bundle to declared files.
            car_argv.extend(["--app-icon", app_icon, "--standalone-icon-behavior", "none"])
        for alternate in attrs.get("alternate_app_icons") or []:
            car_argv.extend(["--alternate-app-icon", alternate])
        if attrs.get("include_all_app_icons"):
            car_argv.append("--include-all-app-icons")
        if accent_color:
            car_argv.extend(["--accent-color", accent_color])
        run_action(
            display_name = "Compile asset catalog · " + ctx["label"]["name"],
            source_files = _action_source_files(asset_catalogs),
            argv = car_argv,
            inputs = asset_catalogs,
            outputs = [asset_car, car_partial_plist],
            env = actool["env"], requires_toolchain = _apple_requires(actool),
            toolchain_identity = actool["identity"],
            depends_on_prior_actions = False,
            identifier = "apple_application_assets_" + product_name,
        )

    metal_library = _apple_compile_metal_library(ctx, attrs, [src for src in all_srcs if src.endswith(".metal")], platform, sdk_variant, minimum_os, xcode_developer_dir, resources_dir, private_header_files + project_header_inputs, "apple_application_metal_" + product_name)

    arch = _apple_default_arch(platform, sdk_variant)
    clang = _resolve_clang(platform, sdk_variant, xcode_developer_dir) if has_clang_sources else None
    swiftc = _resolve_swiftc(platform, sdk_variant, xcode_developer_dir) if swift_srcs else None
    analyzed_swift_flags = swift_flags
    swift_response_inputs = []
    swift_debug_level = ""
    if swiftc and _apple_execution_os() == "macos":
        default_debug = attrs.get("_xcode_swift_debug_default")
        if native_swift or default_debug:
            analyzed_swift_flags, swift_response_inputs = _apple_expand_xcode_response(swift_flags)
        swift_debug_level = _apple_swift_debug_level(analyzed_swift_flags)
        if not swift_debug_level and default_debug == "dwarf":
            # Driver-level -g also runs dsymutil for a combined link.
            swift_flags = ["-Xfrontend", "-g"] + swift_flags
            swift_debug_level = "-g"
    compiler = swiftc or clang
    triple = _apple_triple(platform, target_sdk_version, sdk_variant, arch, False)

    if ctx["verb"] == "run":
        if _apple_execution_os() == "linux":
            fail(ctx["label"]["id"] + ": Linux builds produce an ad-hoc signed application; provision, re-sign, install and launch it with xtool or omarchy-apple-dev's device-run.sh. Simulator execution requires macOS")
        run_dir = ctx["build_dir"] + "/run"
        run_record = run_dir + "/run.json"
        run_log = run_dir + "/run.log"
        # simctl-based runners need `xcrun` on PATH at execution time;
        # resolve it here so the build path stays xcrun-free.
        runner_xcrun = host_which("xcrun") if platform == "ios" and sdk_variant == "simulator" else ""
        run_visible = (ctx.get("run") or {}).get("visible") or False
        prepare_path(run_dir, kind = "directory", identifier = "apple_application_run_dir:" + ctx["label"]["id"])
        run_action(
            display_name = "Launch application · " + ctx["label"]["name"],
            argv = [host_which("sh"), "-c", _apple_application_run_script(ctx["label"]["id"], platform, sdk_variant, runner_xcrun, app_path, bundle_id, run_dir, run_record, run_log, run_visible, minimum_os, attrs.get("device_type") or "", attrs.get("os_version") or "")],
            outputs = [run_dir, run_record, run_log],
            env = compiler["env"], requires_toolchain = _apple_requires(compiler),
            cacheable = False,
            resources = {"slots": {_APPLE_SIMULATOR_CREATION_SLOT: 1}} if runner_xcrun else {},
            toolchain_identity = "struo.apple.application.run.v1\x00" + compiler["identity"],
            identifier = "apple_application_run_" + product_name,
        )
        return {
            "label_id": ctx["label"]["id"],
            "target_kind": "apple_application",
            "app_path": app_path,
            "bundle_id": bundle_id,
            "platform": platform,
            "sdk_variant": sdk_variant,
            "xcode_developer_dir": xcode_developer_dir,
            "product_name": product_name,
        }

    executable = declare_output(executable_dir + "/" + product_name)
    info_plist = declare_output(contents_dir + "/Info.plist")
    compile_module_cache = ctx["build_dir"] + "/ModuleCache/Compile"
    testable_module_cache = ctx["build_dir"] + "/ModuleCache/TestableModule"

    processed_entitlements = ""
    der_entitlements = ""
    entitlements_content = ""
    # Simulator entitlements are DER-encoded with Xcode's derq, which Linux
    # lacks, so only an explicit entitlements file requests them there.
    embeds_simulator_entitlements = sdk_variant == "simulator" and not is_macos and (entitlements or _apple_execution_os() != "linux")
    if entitlements or signing or embeds_simulator_entitlements:
        entitlements_source = _package_relative(ctx, entitlements)
        if entitlements:
            entitlements_path = entitlements_source if entitlements_source.startswith("/") else workspace_root() + "/" + entitlements_source
            entitlements_content = host_file_read(entitlements_path)
        for key, value in entitlements_substitutions.items():
            entitlements_content = entitlements_content.replace("$(" + key + ")", value).replace("${" + key + "}", value)
        if signing:
            entitlements_content = _apple_development_entitlements(ctx, signing, platform, bundle_id, development_team, entitlements_content)
        if embeds_simulator_entitlements:
            entitlements_content = _apple_simulator_entitlements(entitlements_content, development_team, bundle_id)
        processed_entitlements = declare_output(ctx["label"]["name"] + "/processed-entitlements.plist")
        write_path(processed_entitlements, entitlements_content, display_name = "Prepare signing entitlements · " + product_name, source_files = _action_source_files([entitlements_source] if entitlements else []))
        if embeds_simulator_entitlements:
            derq = _resolve_derq(xcode_developer_dir)
            der_entitlements = declare_output(ctx["label"]["name"] + "/processed-entitlements.der")
            run_action(
                display_name = "Encode signing entitlements · " + ctx["label"]["name"],
                source_files = _action_source_files([entitlements_source] if entitlements else []),
                argv = [derq["path"], "query", "-f", "xml", "-i", processed_entitlements, "-o", der_entitlements, "--raw"],
                inputs = [processed_entitlements],
                outputs = [der_entitlements],
                env = derq["env"], requires_toolchain = _apple_requires(derq),
                toolchain_identity = derq["identity"],
                identifier = "apple_application_der_entitlements_" + product_name,
            )

    compile_deps = ctx["deps"]
    system_extensions = []
    system_extension_ids = [_resolve_dep_ref(ref, ctx["label"]["package"]) for ref in attrs.get("system_extensions") or []]
    if system_extension_ids and (not is_macos or application_extension or system_extension):
        fail(ctx["label"]["id"] + ": only a macOS application can embed system_extensions")
    if is_macos:
        compile_deps = []
        available_system_extensions = {}
        for dep in ctx["deps"]:
            if dep.get("system_extension"):
                available_system_extensions[dep["label_id"]] = dep
            else:
                compile_deps.append(dep)
        for dep_id in _unique(system_extension_ids):
            if dep_id not in available_system_extensions:
                fail(ctx["label"]["id"] + ": system_extensions entry `" + dep_id + "` must name a direct macOS system extension dependency")
            system_extensions.append(available_system_extensions[dep_id])
    watch_apps = []
    if platform == "ios":
        # Watch apps are packaging dependencies, never iOS compiler inputs.
        watch_ids = [] if application_extension else [_resolve_dep_ref(ref, ctx["label"]["package"]) for ref in attrs.get("watch_applications") or []]
        compile_deps = []
        for dep in ctx["deps"]:
            if dep.get("target_kind") == "apple_application" and dep.get("platform") == "watchos" and not dep.get("application_extension"):
                if dep.get("label_id") in watch_ids and dep.get("app_path"):
                    watch_apps.append(dep)
            else:
                compile_deps.append(dep)
    deps = _apple_native_deps(ctx, compile_deps)
    _validate_apple_native_deps(deps, ctx["label"]["id"])
    (
        compile_swiftmodule_dirs,
        compile_header_dirs,
        dep_modulemaps,
        dep_hmaps,
        dep_archives,
        framework_search_dirs,
        framework_module_names,
        dep_framework_files,
        dep_sdk_frameworks,
        dep_sdk_dylibs,
        dep_linkopts,
        dep_vfs_overlays,
        plugin_dylibs,
        plugin_executables,
    ) = _collect_dep_compile_inputs(deps, ctx["build_dir"])
    unlinked_framework_labels = {_resolve_dep_ref(ref, ctx["label"]["package"]): True for ref in attrs.get("_xcode_unlinked_frameworks") or []}
    if unlinked_framework_labels:
        linked_framework_names = {
            bundle.get("module_name"): True
            for dep in deps
            if dep.get("label_id") not in unlinked_framework_labels
            for bundle in _apple_dep_framework_bundles(dep, "transitive_link_framework_bundles", False)
        }
        framework_module_names = [name for name in framework_module_names if name in linked_framework_names]
    compile_swiftmodule_inputs = _apple_collect_swiftmodule_inputs(deps)
    alwayslink_archives = _apple_collect_alwayslink_archives(deps)
    runtime_framework_bundles = _apple_collect_runtime_framework_bundles(deps)
    testing_link_flags = []
    if any([dep.get("swift_testing") or dep.get("xctest_support") for dep in deps]):
        if xcode_developer_dir and not compiler.get("toolchain"):
            testing_platform_path = _developer_platform_path(xcode_developer_dir, compiler["sdk_name"])
        else:
            testing_platform_path = _apple_sdk_platform_path(compiler)
        testing_framework_dir = testing_platform_path + "/Developer/Library/Frameworks"
        testing_usr_lib_dir = testing_platform_path + "/Developer/usr/lib"
        framework_search_dirs = _unique(framework_search_dirs + [testing_framework_dir])
        compile_swiftmodule_dirs = _unique(compile_swiftmodule_dirs + [testing_usr_lib_dir])
        testing_link_flags = ["-L", testing_usr_lib_dir, "-Xlinker", "-rpath", "-Xlinker", testing_framework_dir, "-Xlinker", "-rpath", "-Xlinker", testing_usr_lib_dir]
    has_main_source = False
    for src in swift_srcs:
        if _basename(src) == "main.swift":
            has_main_source = True
            break

    swift_linker = swiftc
    if not swift_linker and _apple_exports_swift_modules([dep for dep in deps if dep.get("transitive_archives")]):
        swift_linker = _resolve_swiftc(platform, sdk_variant, xcode_developer_dir)
    link_tool = swift_linker or clang
    swift_identity = list(swift_linker["argv"]) + ["-module-name", module_name] if swift_linker else [clang["clang_path"], "-isysroot", clang["sdk_path"]]
    swift_identity.extend(["-target", triple])
    default_runpath = "@executable_path/../Frameworks" if is_macos else "@executable_path/Frameworks"
    swift_link_output = ([] if attrs.get("_omit_default_runpath") else _apple_default_runpath_flags(default_runpath, linkopts + dep_linkopts)) + [
        "-o",
        executable,
    ] + _apple_reproducible_link_flags()
    # Give the Clang importer a writable module cache under the build directory.
    swift_compile_cache = ["-module-cache-path", compile_module_cache] if swiftc else []
    swift_entitlement_flags = []
    if embeds_simulator_entitlements:
        swift_entitlement_flags = [
            "-Xlinker", "-sectcreate", "-Xlinker", "__TEXT", "-Xlinker", "__entitlements", "-Xlinker", processed_entitlements,
            "-Xlinker", "-sectcreate", "-Xlinker", "__TEXT", "-Xlinker", "__ents_der", "-Xlinker", der_entitlements,
        ]
    swift_parse = ["-parse-as-library"] if swiftc and not has_main_source else []
    # Extensions use the application-extension API surface and entry point.
    swift_extension = ["-application-extension" if swift_linker else "-fapplication-extension"] if application_extension else []
    swift_extension_link = ["-Xlinker", "-e", "-Xlinker", "_NSExtensionMain"] if application_extension else []
    swift_search_flags = []
    bridging_header_path = _apple_external_input(ctx, _package_relative(ctx, bridging_header))
    if swiftc:
        if bridging_header_path:
            swift_search_flags.extend(["-import-objc-header", bridging_header_path])
        for d in compile_swiftmodule_dirs:
            swift_search_flags.extend(["-I", d])
        swift_search_flags.extend(_apple_header_search_flags(compile_header_dirs + private_header_dirs, dep_hmaps, swift = True, quote_map = swift_quote_map))
        for mmap in dep_modulemaps:
            swift_search_flags.extend(["-Xcc", "-fmodule-map-file=" + mmap])
        for overlay in dep_vfs_overlays:
            swift_search_flags.extend(["-Xcc", "-ivfsoverlay", "-Xcc", overlay])
    framework_search_flags = []
    for d in framework_search_dirs:
        framework_search_flags.extend(["-F", d])
    swift_search_flags.extend(framework_search_flags)
    if swiftc:
        _apple_disable_static_framework_autolinking(swift_search_flags, _apple_collect_link_framework_bundles(deps), deps)
    swift_framework_flags = []
    for fw in framework_module_names + sdk_frameworks_attr:
        swift_framework_flags.extend(["-framework", fw])
    for fw in dep_sdk_frameworks:
        if fw not in sdk_frameworks_attr:
            swift_framework_flags.extend(["-framework", fw])
    for fw in weak_sdk_frameworks:
        _apple_append_weak_framework(swift_framework_flags, fw)
    link_flags = ["-l" + dy for dy in sdk_dylibs_attr + [dy for dy in dep_sdk_dylibs if dy not in sdk_dylibs_attr]] + _apple_unique_linkopts(linkopts + dep_linkopts + testing_link_flags)
    response_inputs = []
    if native_swift:
        link_flags, response_inputs = _apple_xcode_linker_response(link_flags)
    link_input_flags = link_flags
    if not swiftc:
        link_input_flags = _apple_application_driver_linkopts(link_flags, clang = False)
        link_flags = link_input_flags if swift_linker else _apple_application_driver_linkopts(link_flags, clang = True)
    can_split_swift = can_split_swift and _apple_swift_can_split_linkopts(link_flags)
    native_pipeline = native_pipeline and can_split_swift
    split_compile = can_split_swift and (bool(response_inputs) or (native_pipeline and has_clang_sources))
    debug_info = [
        flag for i, flag in enumerate(swift_flags)
        if flag in ["-g", "-gdwarf-types", "-gline-tables-only", "-gnone"] and
        (i == 0 or swift_flags[i - 1] not in _APPLE_SWIFT_DRIVER_ONE_OPERAND)
    ] if split_compile else []
    links_swift_ast = bool(debug_info) and debug_info[-1] == "-g"
    emits_swift_module = swiftc and (enable_testing or bool(objc_srcs) or native_pipeline or links_swift_ast)
    swiftmodule = declare_output(module_name + ".swiftmodule") if emits_swift_module else ""
    swiftdoc = declare_output(module_name + ".swiftdoc") if emits_swift_module else ""
    swift_module_sidecars = _apple_swift_module_sidecars(swiftmodule) if emits_swift_module else []
    swift_objc_header = declare_output(module_name + "-Swift.h") if swiftc and objc_srcs else ""
    swift_definition_flags = []
    if swiftc:
        _apple_add_swift_plugin_args(swift_definition_flags, plugin_dylibs, plugin_executables)
        for define in swift_defines:
            swift_definition_flags.extend(["-D", define])
        for define in clang_defines:
            swift_definition_flags.extend(["-Xcc", "-D" + define])
    profile_runtime = _apple_clang_profile_runtime(platform, sdk_variant, xcode_developer_dir)

    compile_header_inputs = private_header_files + (project_header_inputs if swift_quote_map else [])
    module_inputs_for_arch = _apple_swiftmodule_inputs_for_arch(compile_swiftmodule_inputs, arch)
    swift_plugin_inputs = _apple_swift_plugin_inputs(plugin_dylibs, plugin_executables)
    if native_pipeline or split_compile:
        shared_compile = swift_parse + swift_extension + swift_search_flags + swift_definition_flags + _apple_swift_link_flags(swift_flags)
        # A combined Swift driver invocation sees these flags in both
        # phases. An instrumentation change still needs to recompile Swift.
        for i, flag in enumerate(link_flags):
            if flag in ["-profile-generate", "-profile-coverage-mapping"] and (i == 0 or link_flags[i - 1] not in _APPLE_SWIFT_DRIVER_ONE_OPERAND):
                shared_compile.append(flag)
        dep_framework_binaries = {path: True for path in _apple_framework_binary_inputs(deps)}
        native_compile_inputs = _unique(
            swift_srcs + ([bridging_header_path] if bridging_header_path else []) + dep_modulemaps + dep_hmaps + compile_header_inputs +
            module_inputs_for_arch + [path for path in dep_framework_files if path not in dep_framework_binaries] +
            dep_vfs_overlays + swift_plugin_inputs + swift_response_inputs
        )
    if split_compile:
        swift_argv = swift_identity + swift_compile_cache + shared_compile + ["-c"] + (["-enable-batch-mode"] if native_batch else []) + swift_srcs
        swift_inputs = list(native_compile_inputs)
        if native_output_mode == "single-object":
            swift_object_dir = declare_output("Objects/Swift")
            swift_objects = [swift_object_dir + "/0.o"]
            swift_argv.extend(["-o", swift_objects[0]])
        else:
            swift_object_dir = _apple_swift_link_batch_object_dir(swift_argv, swift_inputs, swift_srcs)
            swift_objects = [swift_object_dir + "/" + str(index) + ".o" for index in range(len(swift_srcs))]
    else:
        swift_argv = (
            swift_identity + swift_link_output + swift_compile_cache + swift_entitlement_flags +
            swift_parse + swift_extension + swift_extension_link + swift_search_flags + swift_framework_flags + link_flags + swift_definition_flags
        )
        if swiftc:
            preserve_debug = swift_debug_level not in ["", "-gnone"]
            swift_link_args = swift_argv[1:]
            map_mode = _apple_swift_output_mode(swift_link_args + analyzed_swift_flags, implicit_map = preserve_debug)
            has_response_file = bool(map_mode) and (preserve_debug or map_mode == "batch") and (
                bool(swift_response_inputs) or _apple_swift_link_has_response_file(swift_link_args + swift_flags)
            )
            batch = _apple_execution_os() == "macos" and bool(swift_srcs) and map_mode == "batch" and not has_response_file
            swift_argv.extend(_apple_swift_link_flags(swift_flags, batch = batch) + swift_srcs)
        _apple_append_archives(swift_argv, dep_archives, alwayslink_archives)
        if profile_runtime:
            swift_argv.append(profile_runtime)
        if swiftc:
            swift_inputs = list(swift_srcs)
            swift_object_dir = ""
            if batch or (preserve_debug and map_mode):
                swift_object_dir = _apple_swift_link_batch_object_dir(
                    swift_argv,
                    swift_inputs,
                    swift_srcs,
                    debug = preserve_debug and not batch,
                    insert_before_response = len(swiftc["argv"]) if has_response_file else None,
                )
            if embeds_simulator_entitlements:
                swift_inputs.extend([processed_entitlements, der_entitlements])
            if bridging_header_path and bridging_header_path not in swift_inputs:
                swift_inputs.append(bridging_header_path)
            swift_inputs = _unique(
                swift_inputs + dep_modulemaps + dep_hmaps + compile_header_inputs + dep_archives + module_inputs_for_arch +
                dep_framework_files + dep_vfs_overlays + swift_plugin_inputs + _apple_link_option_inputs(link_input_flags, swift_flags) + response_inputs + swift_response_inputs
            )

    # Emit the application module separately so hosted test bundles can
    # `@testable import` it and mixed-language targets can compile Objective-C
    # sources against the generated Swift compatibility header. The main
    # compile links prebuilt archives, which conflicts with `-emit-module` in a
    # single swiftc invocation, so the module is produced by a compile-only
    # action that reuses the same sources and search paths. Attribute-based
    # entry points require library parsing, while a conventional `main.swift`
    # must retain top-level statements.
    swift_header_print_flags = []
    if bridging_header_path and swift_objc_header and not bridging_header_path.startswith("/"):
        overrides_bridge = _apple_swift_link_has_response_file(swift_flags) or any([
            flag.split("=", 1)[0] in ["-import-objc-header", "-import-bridging-header", "-internal-import-bridging-header"]
            for flag in swift_flags
        ])
        if not overrides_bridge:
            # The output must find the bridge from its own directory, even when
            # another checkout restores it. Swift appends the bridge's basename.
            print_dir = "../" * len(_parent_dir(swift_objc_header).split("/"))
            bridge_dir = _parent_dir(bridging_header_path)
            if bridge_dir:
                print_dir += bridge_dir + "/"
            swift_header_print_flags = ["-Xfrontend", "-bridging-header-directory-for-print", "-Xfrontend", print_dir]
    native_module_action = None
    if emits_swift_module and native_pipeline:
        module_argv = swift_identity + ["-module-cache-path", testable_module_cache] + shared_compile + [
            "-emit-module", "-emit-module-path", swiftmodule, "-avoid-emit-module-source-info",
        ] + _apple_swift_module_only_flags() + swift_header_print_flags
        if swift_objc_header:
            module_argv.extend(["-emit-objc-header", "-emit-objc-header-path", swift_objc_header])
        native_module_action = {
            "argv": module_argv + swift_srcs,
            "inputs": native_compile_inputs,
            "outputs": [swiftmodule, swiftdoc] + swift_module_sidecars + ([swift_objc_header] if swift_objc_header else []),
            "resources": {"memory_bytes": 4 * 1024 * 1024 * 1024},
            "depends_on_prior_actions": False,
            "env": swiftc["env"],
            "toolchain_identity": swiftc["identity"],
            "identifier": "apple_application_module_" + product_name,
            "display_name": "Emit Swift application module · " + product_name,
            "source_files": _action_source_files(native_compile_inputs),
        }
        if split_compile:
            _apple_swift_action(ctx, attrs, swiftc, deps, **native_module_action)
    elif emits_swift_module:
        module_argv = list(swiftc["argv"]) + [
            "-module-name",
            module_name,
            "-target",
            triple,
            "-emit-module",
            "-emit-module-path",
            swiftmodule,
            "-avoid-emit-module-source-info",
        ]
        if enable_testing:
            module_argv.append("-enable-testing")
        if swift_objc_header:
            module_argv.extend([
                "-emit-objc-header",
                "-emit-objc-header-path",
                swift_objc_header,
            ])
        if not has_main_source:
            module_argv.append("-parse-as-library")
        module_argv.extend(["-module-cache-path", testable_module_cache])
        if application_extension:
            module_argv.append("-application-extension")
        if bridging_header_path:
            module_argv.extend(["-import-objc-header", bridging_header_path])
        module_argv.extend(swift_header_print_flags)
        for d in compile_swiftmodule_dirs:
            module_argv.extend(["-I", d])
        module_argv.extend(_apple_header_search_flags(compile_header_dirs + private_header_dirs, dep_hmaps, swift = True, quote_map = swift_quote_map))
        for mmap in dep_modulemaps:
            module_argv.extend(["-Xcc", "-fmodule-map-file=" + mmap])
        for overlay in dep_vfs_overlays:
            module_argv.extend(["-Xcc", "-ivfsoverlay", "-Xcc", overlay])
        for d in framework_search_dirs:
            module_argv.extend(["-F", d])
        _apple_disable_static_framework_autolinking(module_argv, _apple_collect_link_framework_bundles(deps), deps)
        for fw in framework_module_names:
            module_argv.extend(["-framework", fw])
        for fw in sdk_frameworks_attr:
            module_argv.extend(["-framework", fw])
        _apple_add_swift_plugin_args(module_argv, plugin_dylibs, plugin_executables)
        for define in swift_defines:
            module_argv.extend(["-D", define])
        for define in clang_defines:
            module_argv.extend(["-Xcc", "-D" + define])
        for flag in swift_flags:
            module_argv.append(flag)
        for src in swift_srcs:
            module_argv.append(src)
        module_file_map = declare_output("ModuleIntermediates/output-file-map.json")
        write_path(module_file_map, _json_encode({src: {"swiftmodule": ctx["build_dir"] + "/ModuleIntermediates/" + str(index) + ".swiftmodule"} for index, src in enumerate(swift_srcs)}))
        module_argv.extend(["-output-file-map", module_file_map])
        module_inputs = list(swift_srcs) + [module_file_map] + swift_response_inputs
        if bridging_header_path and bridging_header_path not in module_inputs:
            module_inputs.append(bridging_header_path)
        for mmap in dep_modulemaps:
            if mmap not in module_inputs:
                module_inputs.append(mmap)
        for hmap in dep_hmaps:
            if hmap not in module_inputs:
                module_inputs.append(hmap)
        for swiftmodule_input in _apple_swiftmodule_inputs_for_arch(compile_swiftmodule_inputs, arch):
            if swiftmodule_input not in module_inputs:
                module_inputs.append(swiftmodule_input)
        for header in private_header_files + (project_header_inputs if swift_quote_map else []):
            if header not in module_inputs:
                module_inputs.append(header)
        for overlay in dep_vfs_overlays:
            if overlay not in module_inputs:
                module_inputs.append(overlay)
        for f in dep_framework_files:
            if f not in module_inputs:
                module_inputs.append(f)
        for plugin_input in _apple_swift_plugin_inputs(plugin_dylibs, plugin_executables):
            if plugin_input not in module_inputs:
                module_inputs.append(plugin_input)
        _apple_swift_action(ctx, attrs, swiftc, deps,
            argv = module_argv,
            inputs = module_inputs,
            outputs = [swiftmodule, swiftdoc] + swift_module_sidecars + ([swift_objc_header] if swift_objc_header else []),
            resources = {"memory_bytes": 4 * 1024 * 1024 * 1024},
            depends_on_prior_actions = False,
            create_dirs = [ctx["build_dir"] + "/ModuleIntermediates"],
            env = swiftc["env"],
            toolchain_identity = swiftc["identity"],
            identifier = "apple_application_module_" + product_name,
            display_name = "Compile Swift application · " + product_name,
            source_files = _action_source_files(module_inputs),
        )

    if split_compile:
        # Put both Swift phases ahead of the Clang actions that need the header.
        _apple_swift_action(ctx, attrs, swiftc, deps,
            argv = swift_argv,
            inputs = swift_inputs,
            outputs = [swift_object_dir],
            clean_paths = [swift_object_dir],
            create_dirs = [swift_object_dir],
            depends_on_prior_actions = False,
            resources = {"memory_bytes": 4 * 1024 * 1024 * 1024},
            env = swiftc["env"],
            toolchain_identity = swiftc["identity"],
            identifier = "apple_application_compile_" + product_name,
            display_name = "Compile Swift application · " + product_name,
            source_files = _action_source_files(swift_inputs),
        )

    clang_objects = []
    clang_languages = []
    if clang:
        clang_framework_files = _apple_clang_framework_inputs(deps, dep_framework_files)
        clang_flags = _apple_xcode_compiler_flags(ctx, attrs, "clang_flags")
        xcode_warning_flags = {
            language: json_decode(flags)
            for language, flags in (attrs.get("_xcode_clang_warning_flags") or {}).items()
        }
        per_source_clang_flags = attrs.get("per_source_clang_flags") or {}

        def compile_application_source(src, language):
            is_assembly = language == "assembler-with-cpp"
            sanitised = src.replace("/", "_")
            obj = declare_output("Objects/" + sanitised + ".o")
            argv = [
                clang["clangxx_path"] if language == "c++" or language == "objective-c++" else clang["clang_path"],
                "-c",
                "-x",
                language,
                "-arch",
                arch,
                "-isysroot",
                clang["sdk_path"],
                "-target",
                triple,
                "-o",
                obj,
            ] + _apple_clang_debug_prefix_flags()
            if not is_assembly:
                argv.extend(["-fmodules", "-fmodule-name=" + module_name])
            if language == "objective-c" or language == "objective-c++":
                argv.append("-fobjc-arc")
            argv.extend(_apple_header_search_flags(compile_header_dirs + private_header_dirs, dep_hmaps, quote_map = project_quote_map))
            if swift_objc_header:
                argv.extend(["-I", ctx["build_dir"]])
            if not is_assembly:
                for mmap in dep_modulemaps:
                    argv.append("-fmodule-map-file=" + mmap)
            for overlay in dep_vfs_overlays:
                argv.extend(["-ivfsoverlay", overlay])
            if prefix_header and not is_assembly:
                argv.extend(["-include", _apple_external_input(ctx, _package_relative(ctx, prefix_header))])
            for framework_dir in framework_search_dirs:
                argv.extend(["-F", framework_dir])
            for define in clang_defines:
                argv.append("-D" + define)
            argv.extend(xcode_warning_flags.get(language, []))
            for flag in clang_flags:
                if is_assembly and flag.startswith("-std="):
                    continue
                if language != "c++" and language != "objective-c++" and flag.startswith("-std=c++"):
                    continue
                argv.append(flag)
            for flag in json_decode(per_source_clang_flags.get(src) or "[]"):
                if is_assembly and flag.startswith("-std="):
                    continue
                if language != "c++" and language != "objective-c++" and flag.startswith("-std=c++"):
                    continue
                argv.append(flag)
            if "-fcoverage-mapping" in argv:
                argv.append("-fcoverage-compilation-dir=.")
            if not swiftc:
                for index in range(len(argv) - 1):
                    if argv[index] == "-x":
                        language = argv[index + 1]
                clang_languages.append(language)
            argv.append(src)

            inputs = [src]
            if bridging_header_path:
                inputs.append(bridging_header_path)
            if swift_objc_header:
                inputs.append(swift_objc_header)
            if prefix_header and not is_assembly:
                inputs.append(_apple_external_input(ctx, _package_relative(ctx, prefix_header)))
            for header in private_header_files + project_header_inputs:
                if header not in inputs:
                    inputs.append(header)
            for mmap in dep_modulemaps:
                if mmap not in inputs:
                    inputs.append(mmap)
            for hmap in dep_hmaps:
                if hmap not in inputs:
                    inputs.append(hmap)
            for file in clang_framework_files:
                if file not in inputs:
                    inputs.append(file)
            for overlay in dep_vfs_overlays:
                if overlay not in inputs:
                    inputs.append(overlay)
            run_action(
                display_name = "Compile " + src,
                source_files = _action_source_files([src]),
                argv = argv,
                inputs = inputs + _apple_sdk_inputs(),
                outputs = [obj],
                env = clang["env"], requires_toolchain = _apple_requires(clang),
                toolchain_identity = clang["identity"],
                depends_on_prior_actions = False,
                cacheable = not attrs.get("_untracked_header_links"),
                resources = {"memory_bytes": 1024 * 1024 * 1024},
                identifier = "apple_application_clang_compile_" + module_name + "_" + sanitised,
            )
            clang_objects.append(obj)

        for src in objc_srcs:
            compile_application_source(src, _apple_clang_language(attrs, src, "objective-c++" if src.endswith(".mm") else "objective-c"))
        for src in c_srcs:
            compile_application_source(src, _apple_clang_language(attrs, src, "c"))
        for src in cxx_srcs:
            compile_application_source(src, _apple_clang_language(attrs, src, "c++"))
        for src in assembly_srcs:
            compile_application_source(src, "assembler-with-cpp")

    if split_compile:
        link_search_dirs, dep_link_files = _apple_framework_link_interfaces(deps, framework_search_dirs, dep_framework_files)
        link_argv = (
            swift_identity + swift_link_output + swift_entitlement_flags + swift_extension + swift_extension_link +
            [flag for search_dir in link_search_dirs for flag in ["-F", search_dir]] + swift_framework_flags + link_flags + _apple_swift_link_flags(swift_flags) + swift_objects
        )
        _apple_append_archives(link_argv, dep_archives, alwayslink_archives)
        if profile_runtime:
            link_argv.append(profile_runtime)
        link_argv.extend(clang_objects)
        link_inputs = [swift_object_dir] + clang_objects + dep_archives + dep_link_files + _apple_link_option_inputs(link_flags, swift_flags) + response_inputs + swift_response_inputs
        if embeds_simulator_entitlements:
            link_inputs.extend([processed_entitlements, der_entitlements])
        if links_swift_ast:
            link_argv.extend(["-Xlinker", "-add_ast_path", "-Xlinker", swiftmodule])
            link_inputs.append(swiftmodule)
        run_action(
            argv = link_argv,
            inputs = _unique(link_inputs) + _apple_sdk_inputs(),
            outputs = [executable],
            depends_on_prior_actions = False,
            env = swiftc["env"], requires_toolchain = _apple_requires(swiftc),
            toolchain_identity = swiftc["identity"],
            identifier = "apple_application_link_" + product_name,
            display_name = "Link Swift application · " + product_name,
        )
    elif swiftc:
        for obj in clang_objects:
            swift_argv.append(obj)
            if obj not in swift_inputs:
                swift_inputs.append(obj)

        _apple_swift_action(ctx, attrs, swiftc, deps,
            argv = swift_argv,
            inputs = swift_inputs,
            outputs = [executable] + ([swift_object_dir] if swift_object_dir else []),
            clean_paths = [swift_object_dir] if swift_object_dir else [],
            create_dirs = [swift_object_dir] if swift_object_dir else [],
            depends_on_prior_actions = False,
            resources = {"memory_bytes": 4 * 1024 * 1024 * 1024},
            env = swiftc["env"],
            toolchain_identity = swiftc["identity"],
            identifier = "apple_application_compile_" + product_name,
            display_name = "Compile Swift application · " + product_name,
            source_files = _action_source_files(swift_inputs),
        )
        if native_module_action:
            # Keep map-file producers out of the two independent Swift actions' batch.
            _apple_swift_action(ctx, attrs, swiftc, deps, **native_module_action)
    else:
        swift_argv.extend(clang_objects)
        if not swift_linker:
            swift_argv.extend(attrs.get("_xcode_clang_link_flags") or [])
        if "c++" in clang_languages or "objective-c++" in clang_languages:
            if swift_linker:
                swift_argv.append("-lc++")
            else:
                swift_argv[0] = clang["clangxx_path"]
        if "objective-c" in clang_languages or "objective-c++" in clang_languages:
            swift_argv.extend(["-lobjc", "-framework", "Foundation"] if swift_linker else ["-fobjc-link-runtime"])
        run_action(
            argv = swift_argv,
            inputs = _unique(clang_objects + dep_archives + dep_framework_files + _apple_link_option_inputs(link_input_flags) + ([processed_entitlements, der_entitlements] if embeds_simulator_entitlements else [])) + _apple_sdk_inputs(),
            outputs = [executable],
            depends_on_prior_actions = False,
            env = link_tool["env"], requires_toolchain = _apple_requires(link_tool),
            toolchain_identity = link_tool["identity"],
            identifier = "apple_application_clang_link_" + product_name,
            display_name = "Link application · " + product_name,
        )

    codesign = _apple_codesign_with_signing(_resolve_codesign(xcode_developer_dir), signing, ctx["label"]["id"])

    def materialize_application_contents():
        storyboards = [] if platform == "watchos" and not application_extension else None
        files = _apple_materialize_resources(
            ctx,
            resources,
            resources_dir,
            platform,
            minimum_os,
            xcode_developer_dir,
            module_name,
            "apple_application_resource_" + module_name,
            structured_resources,
            watch_storyboards = storyboards,
        )

        frameworks = _apple_embed_framework_bundles(ctx, _apple_collect_runtime_framework_bundles(deps), contents_dir, "Frameworks", codesign, "apple_application_embed")
        bundles = _apple_embed_resource_bundles(ctx, deps, resources_dir, codesign, "apple_application_embed_resource")
        return (files, frameworks, bundles, storyboards)

    # Let independent packaging work join the compiler's batch before the
    # plist merge barrier. Keep the original packaging order around scripts.
    late_packaging = bool(attrs.get("prepackage_actions") or attrs.get("postbuild_actions"))
    if not late_packaging:
        resource_files, embedded_frameworks, embedded_resource_bundles, watch_storyboards = materialize_application_contents()

    device_family_codes = [{"integer": _APPLE_DEVICE_FAMILY_CODES[family]} for family in families if _APPLE_DEVICE_FAMILY_CODES.get(family)]
    xcode_entries = _apple_xcode_build_plist_entries(link_tool["sdk_path"], link_tool.get("sdk_name") or "")
    build_entries = dict(xcode_entries)
    build_entries.update({
        "LSMinimumSystemVersion" if is_macos else "MinimumOSVersion": minimum_os,
        "DTPlatformName": link_tool["sdk_name"],
    })
    build_arrays = {"CFBundleSupportedPlatforms": [_apple_supported_platform(link_tool["sdk_name"])]}
    if device_family_codes:
        build_arrays["UIDeviceFamily"] = device_family_codes
    typed_entries = {key: json_decode(value) for key, value in info_plist_entries.items()}
    if info_plist_template:
        info_plist_source = _package_relative(ctx, info_plist_template)
        info_plist_path = info_plist_source if info_plist_source.startswith("/") else workspace_root() + "/" + info_plist_source
        info_plist_contents = host_file_read(info_plist_path)
        for key, value in info_plist_substitutions.items():
            info_plist_contents = info_plist_contents.replace("$(" + key + ")", value).replace("${" + key + "}", value)
        template_entries = {
            "CFBundleExecutable": product_name,
            "CFBundleIdentifier": bundle_id,
            "CFBundleInfoDictionaryVersion": "6.0",
            "CFBundleName": product_name,
            "CFBundlePackageType": package_type,
        }
        template_entries.update(build_entries)
        info_plist_contents = _apple_plist_with_build_entries(info_plist_contents, template_entries, build_arrays, ["UIDeviceFamily"] + list(xcode_entries.keys()))
        for key, value in [("CFBundleVersion", build_version), ("CFBundleShortVersionString", short_version_string)]:
            if value and key not in typed_entries:
                typed_entries[key] = value
    else:
        plist_entries = {
            key: value
            for key, value in {
                "CFBundleDevelopmentRegion": "en",
                "CFBundleExecutable": product_name,
                "CFBundleIdentifier": bundle_id,
                "CFBundleInfoDictionaryVersion": "6.0",
                "CFBundleName": product_name,
                "CFBundlePackageType": package_type,
                "CFBundleShortVersionString": "1.0" if short_version_string == None else short_version_string,
                "CFBundleVersion": "1" if build_version == None else build_version,
            }.items()
            if value and key not in typed_entries
        }
        plist_entries.update(build_entries)
        info_plist_contents = _render_plist(plist_entries, {}, build_arrays)
    # Like rules_apple's watchos_application, single-target watchOS apps are
    # marked `WKApplication` unless the plist already declares its watch app kind.
    if platform == "watchos" and not application_extension and not any([
        key in typed_entries or _apple_plist_entry(info_plist_contents, key) != None
        for key in ["WKApplication", "WKWatchKitApp"]
    ]):
        typed_entries["WKApplication"] = True
    info_plist_contents = _apple_plist_merge(info_plist_contents, typed_entries)
    privacy_manifests = []
    for bundle in runtime_framework_bundles:
        candidates = [bundle["path"] + "/" + relative for relative in _APPLE_FRAMEWORK_PRIVACY_MANIFESTS]
        privacy_manifests.extend([path for path in bundle.get("files") or [] if path in candidates])
    if asset_car or privacy_manifests:
        # `actool` declares the app icon and other catalog-owned keys in its
        # partial Info.plist, and embedded frameworks' privacy manifests add
        # their tracking domains. Both exist only once their producers run, so
        # the bundle's Info.plist is merged after them, as Xcode does.
        info_plist_base = declare_output("Info.base.plist")
        write_path(info_plist_base, info_plist_contents)
        expand_actions(
            implementation = "apple_info_plist_merge_plan",
            inputs = [info_plist_base] + ([car_partial_plist] if asset_car else []) + privacy_manifests,
            outputs = [info_plist],
            args = {"base": info_plist_base, "partial": car_partial_plist, "privacy_manifests": privacy_manifests, "output": info_plist},
        )
    else:
        write_path(info_plist, info_plist_contents)
    bundle_metadata = [info_plist]
    if not application_extension and not system_extension:
        # Xcode writes the package type and creator code of an application.
        pkg_info = declare_output(contents_dir + "/PkgInfo")
        write_path(pkg_info, "APPL????")
        bundle_metadata.append(pkg_info)

    prepackage_outputs = _apple_run_prepackage_actions(ctx, attrs, [executable] + bundle_metadata, app_path)
    if late_packaging:
        resource_files, embedded_frameworks, embedded_resource_bundles, watch_storyboards = materialize_application_contents()
    resource_files = _unique(resource_files + prepackage_outputs + metal_library)
    watch_install = None
    linked_watch_storyboards = None
    has_packaging_scripts = attrs.get("prepackage_actions") or attrs.get("postbuild_actions")
    if watch_storyboards:
        reserved = [prefix + plist for prefix in _apple_watch_storyboard_prefixes(watch_storyboards) for plist in _WATCH_STORYBOARD_PLISTS]
        linked_watch_storyboards = declare_output("Intermediates/LinkedWatchStoryboards")
        ibtool = _resolve_ibtool(xcode_developer_dir)
        # Link in a separate tree because ibtool can omit plists. Install only
        # its actual files without copying or replacing the rest of the app.
        run_action(
            display_name = "Link WatchKit storyboards · " + module_name,
            argv = _apple_watch_storyboard_link_argv(ibtool, minimum_os, linked_watch_storyboards, sorted(watch_storyboards), module_name),
            inputs = watch_storyboards,
            outputs = [linked_watch_storyboards],
            create_dirs = [linked_watch_storyboards],
            sandbox = "copied-inputs",
            env = ibtool["env"], requires_toolchain = _apple_requires(ibtool),
            toolchain_identity = ibtool["identity"],
            depends_on_prior_actions = False,
            intermediate = True,
            identifier = "apple_application_link_storyboards_" + module_name,
        )
        script_resources = _apple_resource_script_outputs(ctx, attrs, ["prebuild_actions", "prepackage_actions", "postbuild_actions"])
        watch_install = {
            "bundle": app_path,
            "linked": linked_watch_storyboards,
            "reserved": reserved,
            "files": [file for file in resource_files + script_resources if file.startswith(app_path + "/")],
        }
        if has_packaging_scripts:
            _apple_install_watch_application_storyboards(watch_install, resource_files)

    if signing:
        for dep in deps + system_extensions:
            if (dep.get("application_extension") or dep.get("system_extension")) and dep.get("signing") != "development":
                fail(ctx["label"]["id"] + ": application extension `" + (dep.get("label_id") or "") + "` is ad hoc signed and would not install with a development signed host; set signing = \"development\" with its own provisioning_profile on the extension")
    embedded_apps = _apple_embed_application_bundles(ctx, [dep for dep in deps if dep.get("application_extension") and dep.get("app_path")], contents_dir + "/PlugIns", "extension")
    embedded_apps.extend(_apple_embed_application_bundles(ctx, watch_apps, contents_dir + "/Watch", "watch"))
    embedded_apps.extend(_apple_embed_application_bundles(ctx, system_extensions, contents_dir + "/Library/SystemExtensions", "system_extension"))
    embedded_profile = [_apple_embed_provisioning_profile(ctx, signing, contents_dir, platform)] if signing else []

    # Sign the .app bundle itself. Must run after embedded frameworks,
    # app bundles and the provisioning profile land so the bundle's resource
    # envelope seals them.
    app_cs_stamp = declare_output(contents_dir + "/_CodeSignature/CodeResources")
    cs_inputs = [executable] + bundle_metadata + embedded_profile
    if asset_car:
        cs_inputs.append(asset_car)
    cs_inputs.extend(resource_files)
    for stamp in embedded_frameworks["stamps"]:
        cs_inputs.append(stamp)
    cs_inputs.extend(embedded_resource_bundles["paths"])
    cs_inputs.extend(embedded_apps)
    postbuild_inputs = _unique(cs_inputs + embedded_frameworks["files"] + embedded_resource_bundles["files"])
    if watch_storyboards and attrs.get("postbuild_actions"):
        postbuild_inputs = [app_path] + [path for path in postbuild_inputs if path != app_path and not path.startswith(app_path + "/")]
    script_outputs = _apple_run_postbuild_actions(ctx, attrs, postbuild_inputs, app_path)
    cs_inputs = _unique(cs_inputs + script_outputs)
    if linked_watch_storyboards:
        # ibtool can omit plists; hash the declared tree of the files it emitted.
        cs_inputs.append(linked_watch_storyboards)
    resource_files = _unique(resource_files + script_outputs)
    signing_entitlements = ""
    signing_entitlements_content = ""
    if not embeds_simulator_entitlements:
        signing_entitlements = processed_entitlements
        signing_entitlements_content = entitlements_content
    elif entitlements:
        # Xcode signs with a separate empty dictionary when an entitlements file is configured.
        signing_entitlements = declare_output(ctx["label"]["name"] + "/signed-entitlements.plist")
        signing_entitlements_content = _render_plist({})
        write_path(signing_entitlements, signing_entitlements_content, display_name = "Prepare signed simulator entitlements · " + product_name)
    bundle_files = [executable, app_cs_stamp] + bundle_metadata + embedded_profile + resource_files + embedded_frameworks["files"] + embedded_resource_bundles["files"] + embedded_apps + ([asset_car] if asset_car else [])
    # Build scripts may leave undeclared files in the bundle on purpose.
    if not has_packaging_scripts:
        cleanup_files = bundle_files + [ctx["build_dir"] + "/" + contents_dir + "/_CodeSignature"]
        cleanup_identifier = "apple_application_stale_" + product_name
        if watch_install:
            # Only the linker can tell which plist outputs to keep.
            _apple_install_watch_application_storyboards(watch_install, resource_files, cleanup_files, cleanup_identifier)
        else:
            _apple_remove_undeclared_bundle_entries(ctx, app_path, cleanup_files, cleanup_identifier)
    codesign_argv = _apple_codesign_argv(codesign, ctx["build_dir"] + "/" + app_dir, signing_entitlements)
    if signing_entitlements:
        cs_inputs.append(signing_entitlements)
    run_action(
        display_name = "Sign application · " + ctx["label"]["name"],
        source_files = _action_source_files(cs_inputs),
        argv = codesign_argv,
        inputs = cs_inputs + _apple_sdk_inputs(),
        outputs = [executable, app_cs_stamp],
        env = codesign["env"], requires_toolchain = _apple_requires(codesign),
        toolchain_identity = codesign["identity"],
        identifier = "apple_application_codesign_" + product_name,
    )

    transitive_swiftmodule_dirs = []
    transitive_swiftmodule_inputs = []
    if enable_testing and emits_swift_module:
        transitive_swiftmodule_dirs.append(ctx["build_dir"])
        transitive_swiftmodule_inputs.append(swiftmodule)
        for dep in deps:
            for d in dep.get("transitive_swiftmodule_dirs") or []:
                if d and d not in transitive_swiftmodule_dirs:
                    transitive_swiftmodule_dirs.append(d)
            for swiftmodule_input in dep.get("transitive_swiftmodule_inputs") or []:
                if swiftmodule_input and swiftmodule_input not in transitive_swiftmodule_inputs:
                    transitive_swiftmodule_inputs.append(swiftmodule_input)
    transitive_exported_header_dirs = _unique(private_header_dirs + compile_header_dirs)
    transitive_generated_headers = []
    for dep in deps:
        for header in dep.get("transitive_generated_headers") or []:
            if header and header not in transitive_generated_headers:
                transitive_generated_headers.append(header)
    if swift_objc_header and swift_objc_header not in transitive_generated_headers:
        transitive_generated_headers.append(swift_objc_header)
    provider = {
        "label_id": ctx["label"]["id"],
        "target_kind": "apple_application",
        "app_path": app_path,
        "module_name": module_name,
        "app_executable": executable,
        "signing_entitlements_content": signing_entitlements_content,
        "codesign": codesign,
        "application_extension": application_extension,
        "system_extension": system_extension,
        "signing": signing["mode"] if signing else "ad_hoc",
        "host_link_archives": dep_archives,
        "app_files": bundle_files + ([swiftmodule, swiftdoc] if enable_testing and emits_swift_module else []),
        "bundle_id": bundle_id,
        "platform": platform,
        "sdk_variant": sdk_variant,
        "xcode_developer_dir": xcode_developer_dir,
        "product_name": product_name,
        "swiftmodule_dir": ctx["build_dir"] if enable_testing and emits_swift_module else "",
        "transitive_swiftmodule_dirs": transitive_swiftmodule_dirs,
        "transitive_swiftmodule_inputs": transitive_swiftmodule_inputs,
        "transitive_exported_header_dirs": transitive_exported_header_dirs,
        "transitive_modulemaps": dep_modulemaps,
        "transitive_hmaps": dep_hmaps,
        "transitive_generated_headers": transitive_generated_headers,
        "transitive_framework_search_dirs": framework_search_dirs,
        "transitive_framework_files": dep_framework_files,
        "non_clang_framework_files": list(_apple_non_clang_framework_files(deps)),
        "transitive_vfs_overlays": dep_vfs_overlays,
    }
    if ctx["verb"] == "artifact":
        provider["app_icon_files"] = _apple_app_icon_files(asset_catalogs, app_icon) if host_os() == "macos" else []
        return _apple_export_artifact(ctx, provider, info_plist, minimum_os, arch)
    return provider

def _apple_thinning_application(deps, label_id):
    if len(deps) != 1:
        fail(label_id + ": apple_thinned_package requires exactly one apple_application dependency")
    application = deps[0]
    if application.get("target_kind") != "apple_application" or not application.get("app_path"):
        fail(label_id + ": dependency must provide an apple_application bundle")
    if application.get("platform") != "ios":
        fail(label_id + ": apple_thinned_package only supports applications with platform = \"ios\"")
    if application.get("sdk_variant") != "device":
        fail(label_id + ": apple_thinned_package requires an application with sdk_variant = \"device\"")
    return application

def _apple_thinning_adapter():
    return '''require "fileutils"
require "find"
require "json"
require "open3"

ruby_arguments = [
  :ipatool,
  :codesign,
  :zip,
  :input,
  :device,
  :product,
  :target,
  :variants,
  :report,
  :packages,
  :manifest,
  :toolchain,
  :platforms,
]
options = ruby_arguments.zip(ARGV).to_h

def run_quietly(argv, failure, working_directory = nil, input = nil)
  _stdout, _stderr, status = if working_directory && input
    Open3.capture3(*argv, chdir: working_directory, stdin_data: input)
  elsif working_directory
    Open3.capture3(*argv, chdir: working_directory)
  else
    Open3.capture3(*argv)
  end
  raise failure unless status.success?
end

def safe_name(value)
  value.gsub(/[^A-Za-z0-9._-]+/, "-").gsub(/^-+|-+$/, "")
end

# A relative directory lies inside the developer directory the action runs with.
def developer_path(path)
  path.start_with?("/") ? path : File.join(ENV.fetch("DEVELOPER_DIR"), path)
end

begin
  ipatool_argv = [
    options.fetch(:ipatool),
    options.fetch(:input),
    "--create-thinned=#{options.fetch(:device)}",
    "--validate-output",
    "--validate-output-zero-variants",
    "--toolchain=#{developer_path(options.fetch(:toolchain))}",
    "--platforms=#{developer_path(options.fetch(:platforms))}",
    "--json=#{options.fetch(:report)}",
    "--output=#{options.fetch(:variants)}",
    "--quiet",
  ]
  _stdout, _stderr, status = Open3.capture3(*ipatool_argv)
  unless status.success?
    alerts = if File.file?(options.fetch(:report))
      JSON.parse(File.read(options.fetch(:report))).fetch("alerts", [])
    else
      []
    end
    descriptions = alerts.each_with_object([]) do |alert, values|
      values << alert["description"] if alert["level"] == "ERROR" && alert["description"]
    end
    detail = descriptions.empty? ? "Xcode app thinning failed" : descriptions.join("\n")
    raise detail
  end

  report = JSON.parse(File.read(options.fetch(:report)))
  records = report.fetch("thinnedIPAs", []).select do |record|
    Array(record["devices"]).include?(options.fetch(:device))
  end
  raise "Xcode produced no thinned application for #{options.fetch(:device)}" if records.empty?

  records.sort_by! do |record|
    [
      Array(record["devices"]).join(","),
      JSON.generate(Array(record["installTargets"])),
      record.fetch("path"),
    ]
  end
  FileUtils.mkdir_p(options.fetch(:packages))
  fixed_time = Time.utc(1980, 1, 1)
  packages = records.each_with_index.map do |record, index|
    expanded = record.fetch("path")
    applications = Dir.glob(File.join(expanded, "Payload", "*.app")).sort
    raise "thinned output must contain exactly one application bundle" unless applications.length == 1

    signables = []
    Find.find(applications.first) do |path|
      if File.directory?(path) && [".app", ".appex", ".framework", ".xpc"].include?(File.extname(path))
        signables << path
      elsif File.file?(path) && File.extname(path) == ".dylib"
        signables << path
      end
    end
    signables.uniq.sort_by { |path| [-path.count("/"), path] }.each do |path|
      run_quietly(
        [options.fetch(:codesign), "--force", "--sign", "-", "--timestamp=none", path],
        "failed to sign #{File.basename(path)} after app thinning",
      )
    end

    Find.find(expanded) do |path|
      File.utime(fixed_time, fixed_time, path) unless File.symlink?(path)
    end
    suffix = records.length == 1 ? "" : "-#{index + 1}"
    filename = "#{safe_name(options.fetch(:product))}-#{safe_name(options.fetch(:device))}#{suffix}.ipa"
    package = File.join(options.fetch(:packages), filename)
    package_absolute = File.expand_path(package)
    archive_entries = []
    Find.find(expanded) do |path|
      next if path == expanded
      if File.file?(path) || File.symlink?(path)
        archive_entries << path.delete_prefix(expanded + "/")
      end
    end
    archive_entries.sort!
    run_quietly(
      [
        options.fetch(:zip),
        "-X",
        "-q",
        "-y",
        package_absolute,
        "-@",
      ],
      "failed to package #{filename}",
      expanded,
      archive_entries.join("\n") + "\n",
    )
    install_targets = Array(record["installTargets"]).sort_by do |target|
      [target["deviceModel"].to_s, target["operatingSystemVersion"].to_s]
    end
    {
      "path" => package,
      "devices" => Array(record["devices"]).sort,
      "installTargets" => install_targets,
    }
  end

  manifest = {
    "schema" => "struo.apple.thinned-package.v1",
    "target" => options.fetch(:target),
    "deviceModel" => options.fetch(:device),
    "packages" => packages,
  }
  File.write(options.fetch(:manifest), JSON.pretty_generate(manifest) + "\n")
rescue StandardError => error
  warn error.message
  exit 1
end
'''

def _apple_thinned_package_impl(ctx):
    device_model = (ctx["attr"].get("device_model") or "").strip()
    if not device_model:
        fail(ctx["label"]["id"] + ": attribute `device_model` must name an Apple device model, such as `iPhone17,1`")
    if device_model == "all":
        fail(ctx["label"]["id"] + ": attribute `device_model` must name one device model; declare one target per model")

    application = _apple_thinning_application(ctx["deps"], ctx["label"]["id"])
    product_name = application.get("product_name") or ctx["label"]["name"]
    app_path = application["app_path"]
    app_files = application.get("app_files") or [app_path]
    xcode_developer_dir = application.get("xcode_developer_dir") or ""
    tools = _resolve_apple_thinning_tools(xcode_developer_dir)

    staged_app = declare_output("thinning-input/Payload/" + product_name + ".app")
    adapter = declare_output("apple-thinning-package.rb")
    packages = declare_output("ipas")
    manifest = declare_output("thinned-packages.json")
    scratch = ctx["scratch_dir"] + "/apple-thinning"
    variants = scratch + "/variants"
    report = scratch + "/ipatool-report.json"

    copy_path(
        app_path,
        staged_app,
        kind = "tree",
        inputs = app_files,
        toolchain_identity = "struo.apple.thinning.input.v1",
        identifier = "apple_thinned_package_stage:" + ctx["label"]["id"],
        source_files = _action_source_files([app_path]),
    )
    write_path(adapter, _apple_thinning_adapter())
    run_action(
        display_name = "Thin application package · " + ctx["label"]["name"],
        source_files = _action_source_files([adapter, staged_app]),
        argv = [
            tools["ruby"],
            adapter,
            tools["ipatool"],
            tools["codesign"],
            tools["zip"],
            _parent_dir(_parent_dir(staged_app)),
            device_model,
            product_name,
            ctx["label"]["id"],
            variants,
            report,
            packages,
            manifest,
            tools["toolchain_dir"],
            tools["platforms_dir"],
        ],
        inputs = [adapter, staged_app],
        outputs = [packages, manifest],
        clean_paths = [scratch, packages, manifest],
        create_dirs = [scratch],
        env = tools["env"], requires_toolchain = _apple_requires(tools),
        toolchain_identity = tools["identity"] + "\x00device\x00" + device_model,
        identifier = "apple_thinned_package:" + ctx["label"]["id"],
    )
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "apple_thinned_package",
        "device_model": device_model,
        "ipa_directory": packages,
        "manifest": manifest,
    }

def _apple_test_bundle_impl(ctx):
    if _apple_execution_os() == "linux":
        fail(ctx["label"]["id"] + ": apple_test_bundle requires macOS test runtimes; Linux supports cross-compiling applications and libraries only")
    attrs = _resolve_attrs(ctx, ctx["attr"], ctx["label"]["id"], ["product_name"])
    _reject_unsupported_attrs(attrs, ctx["label"]["id"], ["test_host", "entitlements", "destination", "test_plan"])
    platform = attrs["platform"]
    minimum_os = attrs.get("minimum_os") or "13.0"
    target_sdk_version = attrs.get("target_sdk_version") or minimum_os
    sdk_variant = attrs.get("sdk_variant") or "simulator"
    xcode_developer_dir = attrs.get("xcode_developer_dir") or ""
    product_name = attrs.get("product_name") or ctx["label"]["name"]
    bundle_id = attrs.get("bundle_id") or "dev.struo.tests." + product_name
    # The Swift module name must be a valid identifier, while the product name
    # can contain spaces (a bundle named "Alamofire macOS Tests" has module name
    # "Alamofire_macOS_Tests"), so derive the module name separately.
    module_name = _apple_swift_module_name(attrs.get("module_name") or product_name)
    swift_flags = _apple_xcode_compiler_flags(ctx, attrs, "swift_flags")
    clang_flags = _apple_xcode_compiler_flags(ctx, attrs, "clang_flags")
    xcode_warning_flags = {
        language: json_decode(flags)
        for language, flags in (attrs.get("_xcode_clang_warning_flags") or {}).items()
    }
    per_source_clang_flags = attrs.get("per_source_clang_flags") or {}
    coverage = attrs.get("coverage_per_test") or False
    if coverage:
        swift_flags = swift_flags + ["-profile-generate", "-profile-coverage-mapping"]
        clang_flags = clang_flags + ["-fprofile-instr-generate", "-fcoverage-mapping"]
    if ctx["verb"] == "test-discovery" and not coverage:
        fail("Apple test discovery requires coverage_per_test")
    defines = attrs.get("defines") or []
    swift_defines = _unique(defines + (attrs.get("swift_defines") or []))
    clang_defines = _unique(defines + (attrs.get("clang_defines") or []))
    sdk_frameworks = attrs.get("sdk_frameworks") or []
    weak_sdk_frameworks = attrs.get("weak_sdk_frameworks") or []
    sdk_dylibs = attrs.get("sdk_dylibs") or []
    linkopts = attrs.get("linkopts") or []
    bridging_header = attrs.get("bridging_header") or ""
    prefix_header = attrs.get("prefix_header") or ""
    private_header_dirs = []
    for header_dir in (attrs.get("exported_header_dirs") or []) + (attrs.get("private_header_dirs") or []):
        resolved_header_dir = _package_relative(ctx, header_dir)
        absolute_header_dir = resolved_header_dir if resolved_header_dir.startswith("/") else workspace_root() + "/" + resolved_header_dir
        if resolved_header_dir and host_path_exists(absolute_header_dir) and resolved_header_dir not in private_header_dirs:
            private_header_dirs.append(resolved_header_dir)
    private_header_files, _ = _apple_private_header_inputs(ctx, attrs, private_header_dirs)
    project_quote_map, project_header_inputs = _apple_project_quote_map(ctx, attrs)
    swift_quote_map = "" if attrs.get("project_quote_headers_clang_only") else project_quote_map
    private_header_dirs = [_apple_compile_header_dir(ctx, header_dir) for header_dir in private_header_dirs]
    swift_testing = attrs.get("swift_testing") or False
    ui_testing = attrs.get("ui_testing") or False
    test_env = dict(attrs.get("test_env") or {})
    test_arguments = attrs.get("test_arguments") or []
    skipped_tests = attrs.get("skipped_tests") or []
    labels = attrs.get("labels") or []
    resources = attrs.get("resources") or []
    structured_resources = attrs.get("structured_resources") or []
    info_plist_template = attrs.get("info_plist") or ""
    info_plist_substitutions = attrs.get("info_plist_substitutions") or {}

    generated_srcs = _apple_run_prebuild_actions(ctx, attrs)
    all_srcs = _unique(glob(ctx["srcs"]) + _apple_declared_source_paths(ctx) + generated_srcs)
    swift_srcs = _filter_swift_sources(all_srcs)
    objc_srcs = _filter_objc_sources(all_srcs)
    c_srcs = _filter_c_sources(all_srcs)
    cxx_srcs = _filter_cxx_sources(all_srcs)
    assembly_srcs = _filter_assembly_sources(all_srcs)
    if len(swift_srcs) == 0 and len(objc_srcs) == 0 and len(c_srcs) == 0 and len(cxx_srcs) == 0 and len(assembly_srcs) == 0:
        fail("apple_test_bundle " + ctx["label"]["id"] + " has no compilable sources")
    private_header_files = _unique(private_header_files + _filter_by_extensions(generated_srcs, [".h", ".hh", ".hpp", ".hxx", ".inc", ".inl", ".ipp", ".tpp", ".def"]))
    declared_swift_srcs = list(swift_srcs)
    if swift_testing:
        entry_point_source = declare_output("StruoTestEntryPoint.swift")
        write_path(entry_point_source, _apple_swift_testing_entry_point_source())
        swift_srcs = swift_srcs + [entry_point_source]

    test_dir = _test_output_dir(ctx)
    results = test_dir + "/test_results.json"
    log = test_dir + "/swift-testing.log" if swift_testing else test_dir + "/xctest.log"
    native_results = test_dir + "/native_results.txt"
    action_env = {"HOME": test_dir + "/home"}
    requested_simulator = host_env("STRUO_APPLE_SIMULATOR_UDID")
    if requested_simulator:
        action_env["STRUO_APPLE_SIMULATOR_UDID"] = requested_simulator
    for key in test_env:
        action_env[key] = test_env[key]
    arch = host_arch()
    swiftc = _resolve_swiftc(platform, sdk_variant, xcode_developer_dir)
    triple = _apple_triple(platform, target_sdk_version, sdk_variant, arch, False)
    for key in swiftc["env"]:
        action_env[key] = swiftc["env"][key]
    coverage_hook = ""
    if coverage:
        coverage_hook = ctx["build_dir"] + "/coverage/process_hook.dylib"
        coverage_dir = workspace_root() + "/" + test_dir + "/coverage"
        inserted = ((test_env.get("DYLD_INSERT_LIBRARIES") + ":") if test_env.get("DYLD_INSERT_LIBRARIES") else "") + workspace_root() + "/" + coverage_hook
        test_env.update({"LLVM_PROFILE_FILE":coverage_dir + "/%p.profraw", "DYLD_INSERT_LIBRARIES":inserted,
            "STRUO_COVERAGE_LOADED":coverage_dir + "/loaded", "STRUO_COVERAGE_CHILD":coverage_dir + "/children"})
        if ctx["verb"] == "test":
            _apple_coverage_hook_action(ctx, _resolve_clang(platform, sdk_variant, xcode_developer_dir), _resolve_codesign(xcode_developer_dir), triple)

    # XCTest lives in the platform's developer-frameworks tree, not the
    # SDK's default search path. With a developer dir we resolve it
    # directly; otherwise we ask xcrun for `--show-sdk-platform-path`.
    if xcode_developer_dir and not swiftc.get("toolchain"):
        platform_path = _developer_platform_path(xcode_developer_dir, swiftc["sdk_name"])
    else:
        xcrun = host_which("xcrun")
        platform_path = _apple_sdk_platform_path(swiftc)
    xctest_framework_dir = platform_path + "/Developer/Library/Frameworks"
    xctest_usr_lib_dir = platform_path + "/Developer/usr/lib"
    testing_macros_plugin = _swift_testing_macros_plugin(swiftc["swiftc_path"])

    runner_name = product_name + "-Runner"
    runner_bundle_dir = runner_name + ".app"
    runner_bundle_id = bundle_id + ".xctrunner"
    bundle_dir = (runner_bundle_dir + "/PlugIns/" if ui_testing else "") + product_name + ".xctest"
    if platform == "macos" or platform == "macosx":
        test_binary = declare_output(bundle_dir + "/Contents/MacOS/" + product_name)
        info_plist = declare_output(bundle_dir + "/Contents/Info.plist")
        framework_bundle_dir = "Contents/Frameworks"
        framework_loader_path = "@loader_path/../Frameworks"
    else:
        test_binary = declare_output(bundle_dir + "/" + product_name)
        info_plist = declare_output(bundle_dir + "/Info.plist")
        framework_bundle_dir = "Frameworks"
        framework_loader_path = "@loader_path/Frameworks"
    test_bundle_path = ctx["build_dir"] + "/" + bundle_dir
    runner_type = "xcuitest" if ui_testing else ("swift_testing" if swift_testing else "xctest")
    # `xctest` and `simctl` are macOS-only runtime tools. Resolve
    # `xcrun` here so the provider's `command_argv` always carries an
    # absolute path. Outside the test verb the value is
    # informational, but we still emit a resolved path rather than the
    # literal string `xcrun` so consumers don't have to special-case
    # the placeholder.
    runner_xcrun = host_which("xcrun")
    command_argv = [runner_xcrun, "xctest", test_bundle_path]

    test_tool_files = []
    for tool in (ctx.get("deps_by_role") or {}).get("test_tools") or []:
        source = tool.get("app_executable") or tool.get("executable_path")
        if not source:
            fail(ctx["label"]["id"] + ": test_tools dependency has no executable")
        destination = declare_output(tool.get("product_name") or _basename(source))
        copy_path(source, destination, kind = "file", inputs = tool.get("app_files") or tool.get("executable_files") or [source], identifier = "apple_test_tool:" + destination, source_files = _action_source_files([source]))
        test_tool_files.append(destination)

    deps = _apple_native_deps(ctx)
    _validate_apple_native_deps(deps, ctx["label"]["id"])
    needs_swift_testing = swift_testing or any([dep.get("swift_testing") for dep in deps])
    testing_library_dir = _swift_testing_library_dir(swiftc["swiftc_path"], swiftc["sdk_name"]) if needs_swift_testing else ""
    host_ref = attrs.get("_xcode_test_host") or ""
    host_id = _package_relative(ctx, host_ref[2:]) if host_ref else ""
    host_applications = [
        dep
        for dep in deps
        if dep.get("target_kind") == "apple_application" and not dep.get("application_extension") and not dep.get("system_extension") and dep.get("app_executable")
        and (not host_id or dep.get("label_id") == host_id)
    ]
    if host_id and not host_applications:
        fail(ctx["label"]["id"] + ": Xcode test host `" + host_id + "` is not an application with an executable")
    if len(host_applications) > 1:
        fail(ctx["label"]["id"] + ": test bundle has more than one host application executable")
    host_application = host_applications[0] if host_applications else {}
    host_executable = "" if ui_testing else (host_application.get("app_executable") or "")
    host_link_archives = [] if ui_testing else (host_application.get("host_link_archives") or [])
    (
        compile_swiftmodule_dirs,
        compile_header_dirs,
        dep_modulemaps,
        dep_hmaps,
        dep_archives,
        framework_search_dirs,
        framework_module_names,
        dep_framework_files,
        dep_sdk_frameworks,
        dep_sdk_dylibs,
        dep_linkopts,
        dep_vfs_overlays,
        plugin_dylibs,
        plugin_executables,
    ) = _collect_dep_compile_inputs(deps, ctx["build_dir"])
    compile_swiftmodule_inputs = _apple_collect_swiftmodule_inputs(deps)
    dep_archives = [archive for archive in dep_archives if archive not in host_link_archives]
    macro_modules = _apple_collect_macro_module_inputs(deps)
    for target_list, key in [
        (compile_swiftmodule_dirs, "module_dirs"),
        (dep_modulemaps, "modulemaps"),
        (compile_header_dirs, "header_dirs"),
        (framework_search_dirs, "framework_search_dirs"),
        (dep_framework_files, "framework_files"),
        (dep_hmaps, "hmaps"),
        (dep_vfs_overlays, "vfs_overlays"),
        (compile_swiftmodule_inputs, "module_inputs"),
    ]:
        for value in macro_modules[key]:
            if value not in target_list:
                target_list.append(value)
    for archive in macro_modules["archives"]:
        if archive not in dep_archives and archive not in host_link_archives:
            dep_archives.append(archive)
    alwayslink_archives = _apple_collect_alwayslink_archives(deps)
    runtime_framework_bundles, external_frameworks = _apple_test_framework_layout(ctx, deps, bool(host_application))
    runner_xcodebuild = ""
    xctestrun_file = ""
    if ui_testing and not host_application:
        fail(ctx["label"]["id"] + ": user-interface tests require one application target under test")
    if ui_testing and (platform == "macos" or platform == "macosx" or sdk_variant != "simulator"):
        fail(ctx["label"]["id"] + ": user-interface test execution currently supports simulator targets")
    runner_application_path = ctx["build_dir"] + "/" + runner_bundle_dir if ui_testing else ""
    if ctx["verb"] == "test" and host_application and not ui_testing and platform in ["macos", "macosx"]:
        host_application = _apple_sandboxed_test_host(ctx, host_application, xcode_developer_dir)
    # A script can add XCTest cases after analysis, even when its old output only imported Testing.
    native_macos_xctest = platform in ["macos", "macosx"] and (
        not swift_testing or attrs.get("_xcode_generated_test_imports") or _apple_sources_import_xctest(declared_swift_srcs + objc_srcs)
    )
    if ctx["verb"] == "test" and (host_application or native_macos_xctest) and (platform in ["macos", "macosx"] or sdk_variant == "simulator"):
        runner_xcodebuild = xcode_developer_dir + "/usr/bin/xcodebuild" if xcode_developer_dir else host_command([runner_xcrun, "--find", "xcodebuild"], env = swiftc["env"]).strip()
        xctestrun_file = declare_output("runner/tests.xctestrun")
        write_path(
            xctestrun_file,
            _apple_ui_xctestrun(module_name, test_bundle_path, runner_application_path, runner_bundle_id, host_application, xctest_framework_dir, xctest_usr_lib_dir, test_env, test_arguments, skipped_tests) if ui_testing else _apple_xctestrun(module_name, test_bundle_path, host_application, xctest_framework_dir, xctest_usr_lib_dir, test_env, test_arguments, skipped_tests, framework_bundle_dir = framework_bundle_dir),
        )
        command_argv = [runner_xcodebuild, "test-without-building", "-xctestrun", xctestrun_file]
    affected_inputs = list(all_srcs)
    for path in resources + structured_resources + (attrs.get("asset_catalogs") or []):
        resolved = _package_relative(ctx, path)
        if resolved not in affected_inputs:
            affected_inputs.append(resolved)
    if info_plist_template:
        resolved = _package_relative(ctx, info_plist_template)
        if resolved not in affected_inputs:
            affected_inputs.append(resolved)
    provider = {
        "label_id": ctx["label"]["id"],
        "test_bundle_path": test_bundle_path,
        "affected_inputs": affected_inputs,
        "test_info": _apple_test_info(ctx, runner_type, command_argv, action_env, labels, results, log, native_results),
    }
    coverage_tools = None
    if coverage:
        coverage_tools = _apple_coverage_configuration(ctx, provider, swiftc, _file_globs(attrs.get("coverage_sources") or []), affected_inputs)

    link_tool = swiftc
    if swift_srcs:
        swift_argv = list(swiftc["argv"]) + ["-emit-library", "-module-name", module_name, "-target", triple, "-parse-as-library"]
    else:
        link_tool = _resolve_clang(platform, sdk_variant, xcode_developer_dir)
        linker = link_tool["clangxx_path"] if [src for src in objc_srcs + c_srcs + cxx_srcs if _apple_clang_language(attrs, src, "c++" if src in cxx_srcs or src.endswith(".mm") else "c").endswith("++")] else link_tool["clang_path"]
        swift_argv = [linker, "-isysroot", link_tool["sdk_path"], "-target", triple, "-fobjc-link-runtime"]
        if coverage:
            swift_argv.append("-fprofile-instr-generate")
    effective_linkopts = _apple_unique_linkopts(linkopts + dep_linkopts)
    swift_argv.extend([
        "-Xlinker",
        "-bundle",
        "-F",
        xctest_framework_dir,
        "-I",
        xctest_usr_lib_dir,
        "-L",
        xctest_usr_lib_dir,
    ] + _apple_default_runpath_flags(xctest_framework_dir, effective_linkopts) +
        _apple_default_runpath_flags(xctest_usr_lib_dir, effective_linkopts) +
        _apple_default_runpath_flags(framework_loader_path, effective_linkopts) + [
        "-framework",
        "XCTest",
        "-lXCTestSwiftSupport",
        "-o",
        test_binary,
    ] + _apple_reproducible_link_flags())
    if needs_swift_testing:
        if testing_library_dir:
            swift_argv.extend(["-I", testing_library_dir])
        swift_argv.extend(_apple_swift_testing_link_flags(testing_library_dir))
    if swift_testing or attrs.get("_xcode_generated_test_imports"):
        swift_argv.extend(["-load-plugin-library", testing_macros_plugin])
    if host_executable:
        swift_argv.extend([
            "-Xlinker",
            "-bundle_loader",
            "-Xlinker",
            host_executable,
        ])
    if bridging_header and len(swift_srcs) > 0:
        swift_argv.extend(["-import-objc-header", _apple_external_input(ctx, _package_relative(ctx, bridging_header))])
    for d in compile_swiftmodule_dirs:
        swift_argv.extend(["-I", d])
    if swift_srcs:
        swift_argv.extend(_apple_header_search_flags(compile_header_dirs + private_header_dirs, dep_hmaps, swift = True, quote_map = swift_quote_map))
        for mmap in dep_modulemaps:
            swift_argv.extend(["-Xcc", "-fmodule-map-file=" + mmap])
        for overlay in dep_vfs_overlays:
            swift_argv.extend(["-Xcc", "-ivfsoverlay", "-Xcc", overlay])
    for d in framework_search_dirs:
        swift_argv.extend(["-F", d])
    if swift_srcs:
        _apple_disable_static_framework_autolinking(swift_argv, _apple_collect_link_framework_bundles(deps), deps)
    for fw in framework_module_names:
        swift_argv.extend(["-framework", fw])
    for fw in dep_sdk_frameworks:
        swift_argv.extend(["-framework", fw])
    for fw in sdk_frameworks:
        if fw not in dep_sdk_frameworks:
            swift_argv.extend(["-framework", fw])
    for fw in weak_sdk_frameworks:
        _apple_append_weak_framework(swift_argv, fw)
    link_flags = ["-l" + dy for dy in dep_sdk_dylibs + [dy for dy in sdk_dylibs if dy not in dep_sdk_dylibs]] + effective_linkopts
    swift_argv.extend(link_flags)
    if swift_srcs:
        _apple_add_swift_plugin_args(swift_argv, plugin_dylibs, plugin_executables)
        for define in swift_defines:
            swift_argv.extend(["-D", define])
        for define in clang_defines:
            swift_argv.extend(["-Xcc", "-D" + define])
        for flag in _apple_swift_link_flags(swift_flags):
            swift_argv.append(flag)
    # Tests find fixtures and snapshots next to `#filePath`, which Xcode makes
    # absolute. The execution root is substituted at launch, so the action key
    # does not name the checkout.
    for src in swift_srcs:
        swift_argv.append(src if src.startswith("/") else execution_path(src))
    _apple_append_archives(swift_argv, dep_archives, alwayslink_archives)

    swift_inputs = list(swift_srcs)
    if host_executable:
        swift_inputs.append(host_executable)
    if bridging_header and len(swift_srcs) > 0:
        swift_inputs.append(_apple_external_input(ctx, _package_relative(ctx, bridging_header)))
    for header in private_header_files + (project_header_inputs if swift_quote_map else []):
        if header not in swift_inputs:
            swift_inputs.append(header)
    for mmap in dep_modulemaps:
        if mmap not in swift_inputs:
            swift_inputs.append(mmap)
    for hmap in dep_hmaps:
        if hmap not in swift_inputs:
            swift_inputs.append(hmap)
    for ar in dep_archives:
        if ar not in swift_inputs:
            swift_inputs.append(ar)
    for swiftmodule_input in _apple_swiftmodule_inputs_for_arch(compile_swiftmodule_inputs, arch):
        if swiftmodule_input not in swift_inputs:
            swift_inputs.append(swiftmodule_input)
    for f in dep_framework_files:
        if f not in swift_inputs:
            swift_inputs.append(f)
    for overlay in dep_vfs_overlays:
        if overlay not in swift_inputs:
            swift_inputs.append(overlay)
    for plugin_input in _apple_swift_plugin_inputs(plugin_dylibs, plugin_executables):
        if plugin_input not in swift_inputs:
            swift_inputs.append(plugin_input)
    for path in _apple_link_option_inputs(link_flags, swift_flags if swift_srcs else []):
        if path not in swift_inputs:
            swift_inputs.append(path)

    clang_objects = []
    if len(objc_srcs) > 0 or len(c_srcs) > 0 or len(cxx_srcs) > 0 or len(assembly_srcs) > 0:
        clang = _resolve_clang(platform, sdk_variant, xcode_developer_dir)
        clang_framework_files = _apple_clang_framework_inputs(deps, dep_framework_files, macro_modules["non_clang_framework_files"])

        def compile_test_source(src, language):
            is_assembly = language == "assembler-with-cpp"
            sanitised = src.replace("/", "_")
            obj = declare_output("Objects/" + sanitised + ".o")
            argv = [
                clang["clangxx_path"] if language == "c++" or language == "objective-c++" else clang["clang_path"],
                "-c",
                "-x",
                language,
                "-arch",
                arch,
                "-isysroot",
                clang["sdk_path"],
                "-target",
                triple,
                "-F",
                xctest_framework_dir,
                "-I",
                xctest_usr_lib_dir,
                "-o",
                obj,
            ] + _apple_clang_debug_prefix_flags()
            if not is_assembly:
                argv.extend(["-fmodules", "-fmodule-name=" + module_name])
            if language == "objective-c" or language == "objective-c++":
                argv.append("-fobjc-arc")
            if prefix_header:
                argv.extend(["-include", _apple_external_input(ctx, _package_relative(ctx, prefix_header))])
            argv.extend(_apple_header_search_flags(compile_header_dirs + private_header_dirs, dep_hmaps, quote_map = project_quote_map))
            if not is_assembly:
                for mmap in dep_modulemaps:
                    argv.append("-fmodule-map-file=" + mmap)
            for overlay in dep_vfs_overlays:
                argv.extend(["-ivfsoverlay", overlay])
            for framework_dir in framework_search_dirs:
                argv.extend(["-F", framework_dir])
            for define in clang_defines:
                argv.append("-D" + define)
            argv.extend(xcode_warning_flags.get(language, []))
            for flag in clang_flags:
                if is_assembly and flag.startswith("-std="):
                    continue
                if language != "c++" and language != "objective-c++" and flag.startswith("-std=c++"):
                    continue
                argv.append(flag)
            for flag in json_decode(per_source_clang_flags.get(src) or "[]"):
                if is_assembly and flag.startswith("-std="):
                    continue
                if language != "c++" and language != "objective-c++" and flag.startswith("-std=c++"):
                    continue
                argv.append(flag)
            if "-fcoverage-mapping" in argv:
                argv.append("-fcoverage-compilation-dir=.")
            argv.append(src)

            inputs = [src]
            if bridging_header:
                inputs.append(_apple_external_input(ctx, _package_relative(ctx, bridging_header)))
            if prefix_header:
                inputs.append(_apple_external_input(ctx, _package_relative(ctx, prefix_header)))
            for header in private_header_files + project_header_inputs:
                if header not in inputs:
                    inputs.append(header)
            for mmap in dep_modulemaps:
                if mmap not in inputs:
                    inputs.append(mmap)
            for hmap in dep_hmaps:
                if hmap not in inputs:
                    inputs.append(hmap)
            for file in clang_framework_files:
                if file not in inputs:
                    inputs.append(file)
            for overlay in dep_vfs_overlays:
                if overlay not in inputs:
                    inputs.append(overlay)
            run_action(
                display_name = "Compile " + src,
                source_files = _action_source_files([src]),
                argv = argv,
                inputs = inputs + _apple_sdk_inputs(),
                outputs = [obj],
                env = clang["env"], requires_toolchain = _apple_requires(clang),
                toolchain_identity = clang["identity"],
                cacheable = not attrs.get("_untracked_header_links"),
                resources = {"memory_bytes": 1024 * 1024 * 1024},
                identifier = "apple_test_bundle_clang_compile_" + module_name + "_" + sanitised,
            )
            clang_objects.append(obj)

        for src in objc_srcs:
            compile_test_source(src, _apple_clang_language(attrs, src, "objective-c++" if src.endswith(".mm") else "objective-c"))
        for src in c_srcs:
            compile_test_source(src, _apple_clang_language(attrs, src, "c"))
        for src in cxx_srcs:
            compile_test_source(src, _apple_clang_language(attrs, src, "c++"))
        for src in assembly_srcs:
            compile_test_source(src, "assembler-with-cpp")

    for obj in clang_objects:
        swift_argv.append(obj)
        if obj not in swift_inputs:
            swift_inputs.append(obj)

    if swift_srcs:
        _apple_swift_action(ctx, attrs, swiftc, deps,
            argv = swift_argv,
            inputs = swift_inputs,
            outputs = [test_binary],
            resources = {"memory_bytes": 4 * 1024 * 1024 * 1024},
            env = swiftc["env"],
            toolchain_identity = swiftc["identity"],
            identifier = "apple_test_bundle_compile_" + module_name,
            display_name = "Compile Swift test bundle · " + module_name,
            source_files = _action_source_files(swift_inputs),
        )
    else:
        run_action(
            argv = swift_argv,
            inputs = swift_inputs + _apple_sdk_inputs(),
            outputs = [test_binary],
            resources = {"memory_bytes": 2 * 1024 * 1024 * 1024},
            env = link_tool["env"], requires_toolchain = _apple_requires(link_tool),
            toolchain_identity = link_tool["identity"],
            identifier = "apple_test_bundle_link_" + module_name,
            display_name = "Link test bundle · " + module_name,
            source_files = _action_source_files(swift_inputs),
        )

    if info_plist_template:
        info_plist_source = _package_relative(ctx, info_plist_template)
        info_plist_path = info_plist_source if info_plist_source.startswith("/") else workspace_root() + "/" + info_plist_source
        info_plist_contents = host_file_read(info_plist_path)
        for key, value in info_plist_substitutions.items():
            info_plist_contents = info_plist_contents.replace("$(" + key + ")", value).replace("${" + key + "}", value)
        write_path(info_plist, info_plist_contents)
    else:
        plist_entries = {
            "CFBundleDevelopmentRegion": "en",
            "CFBundleExecutable": product_name,
            "CFBundleIdentifier": bundle_id,
            "CFBundleInfoDictionaryVersion": "6.0",
            "CFBundleName": product_name,
            "CFBundlePackageType": "BNDL",
            "CFBundleShortVersionString": "1.0",
            "CFBundleVersion": "1",
            "MinimumOSVersion": minimum_os,
        }
        write_path(info_plist, _render_plist(plist_entries, {"XCTContainsUITests": True} if ui_testing else {}))

    resource_destination = bundle_dir + "/Contents/Resources" if platform == "macos" or platform == "macosx" else bundle_dir
    prepackage_outputs = _apple_run_prepackage_actions(ctx, attrs, [test_binary, info_plist], test_bundle_path)
    resource_files = _apple_materialize_resources(
        ctx,
        resources,
        resource_destination,
        platform,
        minimum_os,
        xcode_developer_dir,
        module_name,
        "apple_test_bundle_resource_" + module_name,
        structured_resources,
    )
    resource_files = _unique(resource_files + prepackage_outputs)

    asset_catalogs = [_apple_external_input(ctx, _apple_resource_path(ctx, catalog)) for catalog in (attrs.get("asset_catalogs") or [])]
    asset_files = []
    if asset_catalogs:
        actool = _resolve_actool(xcode_developer_dir)
        asset_car = declare_output(resource_destination + "/Assets.car")
        asset_partial_plist = declare_output("assetcatalog-info.plist")
        run_action(
            display_name = "Compile test assets · " + ctx["label"]["name"],
            source_files = _action_source_files(asset_catalogs),
            argv = [actool["actool_path"]] + _apple_actool_paths(asset_catalogs) + [
                "--compile",
                execution_path(ctx["build_dir"] + "/" + resource_destination),
                "--platform",
                _apple_actool_platform(platform, sdk_variant),
                "--minimum-deployment-target",
                minimum_os,
                "--bundle-identifier",
                bundle_id,
                "--output-partial-info-plist",
                execution_path(asset_partial_plist),
            ],
            inputs = asset_catalogs,
            outputs = [asset_car, asset_partial_plist],
            create_dirs = [ctx["build_dir"] + "/" + resource_destination],
            env = actool["env"], requires_toolchain = _apple_requires(actool),
            toolchain_identity = actool["identity"],
            identifier = "apple_test_bundle_assets_" + module_name,
        )
        asset_files.extend([asset_car, asset_partial_plist])

    codesign = _resolve_codesign(xcode_developer_dir)
    embedded_frameworks = _apple_embed_framework_bundles(
        ctx,
        runtime_framework_bundles,
        bundle_dir,
        framework_bundle_dir,
        codesign,
        "apple_test_bundle_embed",
    )
    embedded_resource_bundles = _apple_embed_resource_bundles(
        ctx,
        deps + [{"transitive_resource_bundles": macro_modules["resource_bundles"]}],
        resource_destination,
        codesign,
        "apple_test_bundle_embed_resource",
    )
    if platform == "macos" or platform == "macosx":
        test_cs_stamp = declare_output(bundle_dir + "/Contents/_CodeSignature/CodeResources")
    else:
        test_cs_stamp = declare_output(bundle_dir + "/_CodeSignature/CodeResources")
    test_codesign_inputs = [test_binary, info_plist]
    test_codesign_inputs.extend(resource_files)
    test_codesign_inputs.extend(asset_files)
    test_codesign_inputs.extend(embedded_frameworks["stamps"])
    test_codesign_inputs.extend(embedded_resource_bundles["paths"])
    script_outputs = _apple_run_postbuild_actions(ctx, attrs, _unique(test_codesign_inputs + embedded_frameworks["files"] + embedded_resource_bundles["files"]), test_bundle_path)
    test_codesign_inputs = _unique(test_codesign_inputs + script_outputs)
    resource_files = _unique(resource_files + script_outputs)
    run_action(
        display_name = "Sign test bundle · " + ctx["label"]["name"],
        source_files = _action_source_files(test_codesign_inputs),
        argv = [codesign["codesign_path"], "--force", "--sign", "-", "--timestamp=none", test_bundle_path],
        inputs = test_codesign_inputs + _apple_sdk_inputs(),
        outputs = [test_binary, test_cs_stamp],
        env = codesign["env"], requires_toolchain = _apple_requires(codesign),
        toolchain_identity = codesign["identity"],
        identifier = "apple_test_bundle_codesign_" + module_name,
    )

    runner_files = []
    if ui_testing:
        runner_source = platform_path + "/Developer/Library/Xcode/Agents/XCTRunner.app"
        runner_template = declare_output("runner-template/XCTRunner.app")
        materialize_host_tree(runner_source, runner_template)
        runner_executable = declare_output(runner_bundle_dir + "/" + runner_name)
        runner_pkg_info = declare_output(runner_bundle_dir + "/PkgInfo")
        runner_info_plist = declare_output(runner_bundle_dir + "/Info.plist")
        copy_path(
            runner_template + "/XCTRunner",
            runner_executable,
            inputs = [runner_template],
            identifier = "apple_ui_test_runner_executable_" + module_name,
            source_files = _action_source_files([runner_template + "/XCTRunner"]),
        )
        copy_path(
            runner_template + "/PkgInfo",
            runner_pkg_info,
            inputs = [runner_template],
            identifier = "apple_ui_test_runner_pkg_info_" + module_name,
            source_files = _action_source_files([runner_template + "/PkgInfo"]),
        )
        runner_info_contents = host_command([host_which("plutil"), "-convert", "xml1", "-o", "-", runner_source + "/Info.plist"])
        runner_info_contents = runner_info_contents.replace("$(WRAPPEDPRODUCTNAME)", runner_name)
        runner_info_contents = runner_info_contents.replace("$(WRAPPEDPRODUCTBUNDLEIDENTIFIER)", runner_bundle_id)
        write_path(runner_info_plist, runner_info_contents)
        runner_files.extend([runner_executable, runner_pkg_info, runner_info_plist])

        private_framework_dir = platform_path + "/Developer/Library/PrivateFrameworks"
        runner_frameworks = [
            [xctest_framework_dir + "/XCTest.framework", "XCTest.framework"],
            [xctest_framework_dir + "/XCUIAutomation.framework", "XCUIAutomation.framework"],
            [xctest_framework_dir + "/Testing.framework", "Testing.framework"],
            [private_framework_dir + "/XCTAutomationSupport.framework", "XCTAutomationSupport.framework"],
            [private_framework_dir + "/XCTestCore.framework", "XCTestCore.framework"],
            [private_framework_dir + "/XCTestSupport.framework", "XCTestSupport.framework"],
        ]
        xcunit = private_framework_dir + "/XCUnit.framework"
        if host_path_exists(xcunit):
            runner_frameworks.append([xcunit, "XCUnit.framework"])
        else:
            prepare_path(runner_application_path + "/Frameworks/XCUnit.framework", kind = "remove")
        for source, name in runner_frameworks:
            destination = declare_output(runner_bundle_dir + "/Frameworks/" + name)
            materialize_host_tree(source, destination)
            runner_files.append(destination)
        swift_support = declare_output(runner_bundle_dir + "/Frameworks/libXCTestSwiftSupport.dylib")
        materialize_host_file(xctest_usr_lib_dir + "/libXCTestSwiftSupport.dylib", swift_support)
        runner_files.append(swift_support)

        runner_cs_stamp = declare_output(runner_bundle_dir + "/_CodeSignature/CodeResources")
        runner_codesign_inputs = list(runner_files)
        runner_codesign_inputs.extend([test_binary, info_plist, test_cs_stamp])
        runner_codesign_inputs.extend(resource_files)
        runner_codesign_inputs.extend(asset_files)
        runner_codesign_inputs.extend(embedded_frameworks["stamps"])
        runner_codesign_inputs.extend(embedded_resource_bundles["paths"])
        run_action(
            display_name = "Sign UI test runner · " + ctx["label"]["name"],
            source_files = _action_source_files(runner_codesign_inputs),
            argv = [codesign["codesign_path"], "--force", "--sign", "-", "--timestamp=none", runner_application_path],
            inputs = runner_codesign_inputs + _apple_sdk_inputs(),
            outputs = [runner_executable, runner_cs_stamp],
            env = codesign["env"], requires_toolchain = _apple_requires(codesign),
            toolchain_identity = codesign["identity"],
            identifier = "apple_ui_test_runner_codesign_" + module_name,
        )
        runner_files.append(runner_cs_stamp)

    if coverage and ctx["verb"] in ["test", "test-discovery"]:
        inventory = provider["test_inventory"]
        run_action(argv = [coverage_tools["python"], "-c", "import json,pathlib,sys;pathlib.Path(sys.argv[1]).resolve(strict=True);pathlib.Path(sys.argv[2]).write_text(json.dumps({'schema':'struo.test_inventory.v1','target':sys.argv[3],'units':[sys.argv[3]+'::invocation']}))", test_binary, inventory, ctx["label"]["id"]],
            inputs = [test_binary], outputs = [inventory], create_dirs = [test_dir], cacheable = False, identifier = ctx["label"]["id"] + ":coverage-discovery")
    if ctx["verb"] == "test":
        cases_file = test_dir + "/cases.jsonl"
        case_filters = (ctx.get("test") or {}).get("filters") or []
        if coverage and case_filters:
            if case_filters != [ctx["label"]["id"] + "::invocation"]:
                fail("coverage_per_test accepts only the complete Apple invocation unit")
            case_filters = []
        selector_prefix = ctx["label"]["id"] + "::"
        selectors = []
        for case_filter in case_filters:
            if case_filter.startswith(selector_prefix):
                selectors.append(case_filter[len(selector_prefix):])
            else:
                selectors.append(case_filter)
        for selector in selectors:
            if selector in skipped_tests or selector.split("/", 1)[0] in skipped_tests:
                fail("test selector `" + selector + "` is excluded by skipped_tests")
        xctest_spec = ",".join(selectors) if selectors else "All"
        # The XCTest host reports what it chooses to; the testing library's own
        # entry point reports through the event stream, which names every test
        # and what became of it. Take the second path when nothing else in the
        # bundle needs the XCTest host, since only that host runs XCTest cases.
        event_stream = test_dir + "/events.jsonl"
        structured_swift_testing = (
            swift_testing and
            (platform == "macos" or platform == "macosx") and
            not host_application and
            not native_macos_xctest and
            _apple_swift_testing_helper(swiftc["swiftc_path"]) != ""
        )
        if structured_swift_testing:
            action_env["STRUO_TEST_RESULTS"] = results
            action_env["STRUO_TEST_EVENT_STREAM"] = event_stream
            action_env["STRUO_TEST_TARGET"] = ctx["label"]["id"]
            action_env["STRUO_TEST_LOG"] = log
            action_env["STRUO_TEST_NATIVE_RESULTS"] = native_results
        runner_slots = {}
        if platform == "macos" or platform == "macosx":
            if xctestrun_file:
                runner_argv = [runner_xcodebuild, "test-without-building", "-xctestrun", xctestrun_file, "-destination", "platform=macOS,arch=" + arch, "-parallel-testing-enabled", "NO"]
                for skipped_test in skipped_tests:
                    runner_argv.append("-skip-testing:" + module_name + "/" + skipped_test)
                for selector in selectors:
                    runner_argv.append("-only-testing:" + module_name + "/" + selector)
            elif structured_swift_testing:
                runner_argv = [
                    _apple_swift_testing_helper(swiftc["swiftc_path"]),
                    "--test-bundle-path",
                    test_binary,
                    "--testing-library",
                    "swift-testing",
                    "--event-stream-output-path",
                    event_stream,
                    "--event-stream-version",
                    "0",
                ]
                for selector in selectors:
                    runner_argv.extend(["--filter", _apple_swift_testing_filter(selector)])
            else:
                runner_argv = [runner_xcrun, "xctest"]
                if skipped_tests and not selectors:
                    runner_argv.extend(["-XCTestInvertScope", "YES"])
                    xctest_spec = ",".join(skipped_tests)
                runner_argv.extend(["-XCTest", xctest_spec, test_bundle_path])
            runner_command = """cd {workspace}
DYLD_LIBRARY_PATH={usr_lib}${{DYLD_LIBRARY_PATH:+:$DYLD_LIBRARY_PATH}} DYLD_FALLBACK_FRAMEWORK_PATH={frameworks}${{DYLD_FALLBACK_FRAMEWORK_PATH:+:$DYLD_FALLBACK_FRAMEWORK_PATH}} {command}""".format(
                workspace = _shell_literal(workspace_root()),
                usr_lib = _shell_literal(xctest_usr_lib_dir),
                frameworks = _shell_literal(xctest_framework_dir),
                command = _shell_words(runner_argv),
            )
        elif sdk_variant == "simulator":
            # Finding or creating the simulator holds the creation slot only
            # for that step, so batches still run their tests in parallel.
            simulator_dir = ctx["build_dir"] + "/simulator/" + ((ctx.get("test") or {}).get("batch_id") or "default")
            simulator_id_file = simulator_dir + "/simulator_id"
            select_env = {"PATH": "/usr/bin:/bin"}
            if requested_simulator:
                select_env["STRUO_APPLE_SIMULATOR_UDID"] = requested_simulator
            run_action(
                display_name = "Select simulator · " + ctx["label"]["name"],
                argv = [host_which("sh"), "-c", "set -eu\n" + _apple_simulator_selection_script(runner_xcrun, platform, attrs.get("device_type") or "", attrs.get("os_version") or "") + "printf '%s' \"$simulator_id\" > " + _shell_literal(simulator_id_file) + "\n"],
                outputs = [simulator_id_file],
                create_dirs = [simulator_dir],
                env = select_env,
                cacheable = False,
                resources = {"slots": {_APPLE_SIMULATOR_CREATION_SLOT: 1}},
                identifier = "apple_simulator_select:" + ctx["label"]["id"],
            )
            runner_files.append(simulator_id_file)
            simulator_setup = """simulator_id=$(cat {simulator_id_file})
{xcrun} simctl boot "$simulator_id" >/dev/null 2>&1 || true""".format(simulator_id_file = _shell_literal(simulator_id_file), xcrun = _shell_literal(runner_xcrun)) + """
{xcrun} simctl bootstatus "$simulator_id" -b
""".format(xcrun = _shell_literal(runner_xcrun))
            if host_application:
                hosted_argv = [runner_xcodebuild, "test-without-building", "-xctestrun", xctestrun_file]
                for skipped_test in skipped_tests:
                    hosted_argv.append("-skip-testing:" + module_name + "/" + skipped_test)
                for selector in selectors:
                    hosted_argv.append("-only-testing:" + module_name + "/" + selector)
                install_application = _apple_ui_test_install_script(runner_xcrun, host_application.get("bundle_id") or "", host_application["app_path"]) if ui_testing else ""
                # Every batch picks the same booted simulator, and a second
                # launch of the same host kills the first before it connects.
                runner_slots["apple-simulator-host:" + (host_application.get("bundle_id") or host_application["app_path"])] = 1
                runner_command = simulator_setup + install_application + """
{command} -destination "id=$simulator_id"
""".format(command = _shell_words(hosted_argv))
            else:
                external_dirs = {_parent_dir(bundle["path"]): True for bundle in external_frameworks}
                runtime_dirs = [_apple_workspace_absolute(directory) for directory in framework_search_dirs if directory in external_dirs]
                framework_env = "SIMCTL_CHILD_DYLD_FRAMEWORK_PATH=" + _shell_literal(":".join(runtime_dirs)) + " " if runtime_dirs else ""
                runner_command = simulator_setup + """
tmpdir=$(mktemp -d "${{TMPDIR:-/tmp}}/struo-xctest.XXXXXX")
trap 'rm -rf "$tmpdir"' EXIT
cp -R {bundle} "$tmpdir/"
find "$tmpdir/{bundle_name}" -type d -exec chmod 755 {{}} +
find "$tmpdir/{bundle_name}" -type f -exec chmod 644 {{}} +
chmod 755 "$tmpdir/{bundle_name}/{binary_name}"
{framework_env}SIMCTL_CHILD_DYLD_LIBRARY_PATH={usr_lib} SIMCTL_CHILD_DYLD_FALLBACK_FRAMEWORK_PATH={frameworks} {xcrun} simctl spawn "$simulator_id" {xctest_agent} -XCTest {xctest_spec} "$tmpdir/{bundle_name}"
""".format(
                xcrun = _shell_literal(runner_xcrun),
                bundle = _shell_literal(test_bundle_path),
                bundle_name = bundle_dir,
                binary_name = product_name,
                usr_lib = _shell_literal(xctest_usr_lib_dir),
                frameworks = _shell_literal(xctest_framework_dir),
                framework_env = framework_env,
                xctest_agent = _shell_literal(platform_path + "/Developer/Library/Xcode/Agents/xctest"),
                xctest_spec = _shell_literal(xctest_spec),
            )
        else:
            fail(ctx["label"]["id"] + ": apple_test_bundle execution supports macos and simulator targets; device runners need xctestrun support")
        if coverage:
            coverage_keys = ["LLVM_PROFILE_FILE", "DYLD_INSERT_LIBRARIES", "STRUO_COVERAGE_LOADED", "STRUO_COVERAGE_CHILD"]
            if sdk_variant == "simulator" and platform not in ["macos", "macosx"] and not host_application:
                runner_command = "\n".join(["export SIMCTL_CHILD_" + key + "=" + _shell_literal(test_env[key]) for key in coverage_keys]) + "\n" + runner_command
            elif not xctestrun_file:
                runner_command = "\n".join(["export " + key + "=" + _shell_literal(test_env[key]) for key in coverage_keys]) + "\n" + runner_command
        script = """set -eu
mkdir -p "$HOME"
log={log}
results={results}
native_results={native_results}
status_file={status_file}
: > "$native_results"
: > "$status_file"
(
  set +e
  (
{runner_command}
  )
  status=$?
  printf '%s\\n' "$status" > "$status_file"
) 2>&1 | tee "$log" >/dev/null
status=$(cat "$status_file")
cp "$log" "$native_results"
if [ "$status" -ne 0 ]; then cat "$log" >&2; fi
{report_script}
exit "$status"
""".format(
            test_dir = _shell_literal(test_dir),
            log = _shell_literal(log),
            results = _shell_literal(results),
            native_results = _shell_literal(native_results),
            status_file = _shell_literal(test_dir + "/runner-status"),
            runner_command = runner_command,
            report_script = "" if structured_swift_testing else _apple_test_report_script(
                declared_swift_srcs,
                cases_file,
                ctx["label"]["id"],
                runner_type,
                selectors,
                host_which("awk"),
                generated = attrs.get("_xcode_generated_test_imports") and not ui_testing,
            ),
        )
        test_inputs = [test_binary, info_plist, test_cs_stamp]
        if coverage:
            test_inputs.append(coverage_hook)
        test_inputs.extend(test_tool_files)
        test_inputs.extend(resource_files)
        test_inputs.extend(asset_files)
        test_inputs.extend(runner_files)
        if xctestrun_file:
            test_inputs.append(xctestrun_file)
        for app_file in host_application.get("app_files") or []:
            if app_file not in test_inputs:
                test_inputs.append(app_file)
        test_inputs.extend(embedded_frameworks["paths"])
        for bundle in external_frameworks:
            test_inputs.extend(bundle.get("files") or [bundle["path"]])
        test_inputs.extend(embedded_resource_bundles["paths"])
        for src in swift_srcs:
            if src not in test_inputs:
                test_inputs.append(src)
        prepare_path(test_dir, kind = "directory", identifier = "apple_" + runner_type + "_test_dir:" + ctx["label"]["id"])
        run_action(
            display_name = "Run Apple tests · " + ctx["label"]["name"],
            source_files = _action_source_files(test_inputs),
            argv = [host_which("sh"), "-c", script],
            inputs = test_inputs,
            outputs = [test_dir],
            clean_paths = [test_dir + "/coverage"] if coverage else [],
            create_dirs = [test_dir + "/coverage"] if coverage else [],
            env = action_env,
            # Test runners are always re-run: their outcome depends on
            # simulator state, network availability, and other runtime
            # signals that no input digest can capture, so a cache hit
            # would surface a stale pass or an unreproducible failure.
            cacheable = False,
            resources = {"slots": runner_slots},
            toolchain_identity = "struo.apple." + runner_type + ".runner.v2\x00" + swiftc["identity"],
            identifier = "apple_" + runner_type + ":" + ctx["label"]["id"],
        )
        if coverage:
            _apple_coverage_finish(ctx, coverage_tools, test_binary, results, native_results, coverage_hook)

    return provider

def _swiftpm_sanitize(value):
    lowered = value.lower()
    out = ""
    previous_dash = False
    for index in range(len(lowered)):
        character = lowered[index]
        allowed = character in "abcdefghijklmnopqrstuvwxyz0123456789"
        if allowed:
            out += character
            previous_dash = False
        elif out and not previous_dash:
            out += "-"
            previous_dash = True
    if _ends_with(out, "-"):
        out = out[:len(out) - 1]
    return out or "package"

def _swiftpm_normalized_pin(raw):
    state = raw.get("state") or {}
    identity = raw.get("identity") or raw.get("package") or ""
    location = raw.get("location") or raw.get("repositoryURL") or ""
    if not identity and location:
        identity = _basename(location)
        if _ends_with(identity, ".git"):
            identity = identity[:len(identity) - 4]
    if not identity:
        fail("Package.resolved contains a pin without an identity or location")
    return {
        "identity": identity.lower(),
        "raw_identity": identity,
        "kind": raw.get("kind") or "remoteSourceControl",
        "location": location,
        "version": state.get("version") or "",
        "revision": state.get("revision") or "",
        "branch": state.get("branch") or "",
        "checksum": state.get("checksum") or raw.get("checksum") or "",
    }

def _swiftpm_resolved_raw_pins(document):
    version = document.get("version")
    if version == 1:
        return (document.get("object") or {}).get("pins") or []
    elif version == 2 or version == 3:
        return document.get("pins") or []
    fail("unsupported Package.resolved schema version `" + str(version) + "`; expected 1, 2, or 3")

def _swiftpm_resolved_pins(document, mirrors = {}):
    pins = []
    seen = {}
    for raw in _swiftpm_resolved_raw_pins(document):
        if document["version"] == 1:
            original = raw.get("repositoryURL") or ""
            location = mirrors.get(original) or original
            identity = _basename(location)
            if identity.endswith(".git"):
                identity = identity[:-4]
            identity = identity.lower()
            raw = dict(raw, identity = identity, location = location, kind = "localSourceControl" if location.startswith("/") else "remoteSourceControl")
        pin = _swiftpm_normalized_pin(raw)
        identity = pin["identity"]
        if identity in seen:
            fail("Package.resolved contains duplicate identity `" + identity + "`")
        seen[identity] = True
        pins.append(pin)
    return pins

def _swiftpm_visit_graph_node(node, nodes, visiting, depth):
    identity = (node.get("identity") or node.get("name") or "").lower()
    if not identity:
        fail("Swift package graph contains a dependency without an identity")
    if depth > 1024:
        fail("Swift package graph exceeds the maximum dependency depth of 1024")
    if visiting.get(identity):
        fail("Swift package graph contains a dependency cycle through `" + identity + "`")
    existing = nodes.get(identity)
    if existing:
        return
    visiting[identity] = True
    dependencies = []
    for child in node.get("dependencies") or []:
        child_identity = (child.get("identity") or child.get("name") or "").lower()
        if not child_identity:
            fail("Swift package graph dependency under `" + identity + "` has no identity")
        if child_identity not in dependencies:
            dependencies.append(child_identity)
        _swiftpm_visit_graph_node(child, nodes, visiting, depth + 1)
    visiting.pop(identity)
    nodes[identity] = {
        "identity": identity,
        "name": node.get("name") or identity,
        "location": node.get("url") or "",
        "path": node.get("path") or "",
        "version": node.get("version") or "",
        "dependencies": dependencies,
    }

def _swiftpm_graph_nodes(root):
    nodes = {}
    visiting = {}

    for dependency in root.get("dependencies") or []:
        _swiftpm_visit_graph_node(dependency, nodes, visiting, 1)
    return nodes

def _swiftpm_parse_version(text):
    metadata = text.split("+")
    identifiers = "0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ-."
    if len(metadata) > 2 or (len(metadata) == 2 and any([character not in identifiers for character in metadata[1].elems()])):
        return None
    text = metadata[0]
    separator = text.find("-")
    core = text[:separator] if separator >= 0 else text
    parts = core.split(".")
    if len(parts) != 3 or not all([part and all([character in "0123456789" for character in part.elems()]) for part in parts]):
        return None
    if separator >= 0 and any([character not in identifiers for character in text[separator + 1:].elems()]):
        return None
    return {"core": [int(part) for part in parts], "pre": text[separator + 1:].split(".") if separator >= 0 else []}

def _swiftpm_version_less(left, right):
    if left["core"] != right["core"]:
        return left["core"] < right["core"]
    if not left["pre"] or not right["pre"]:
        return len(left["pre"]) > len(right["pre"])
    for a, b in zip(left["pre"], right["pre"]):
        if a == b:
            continue
        if a.isdigit() and b.isdigit():
            return int(a) < int(b)
        if a.isdigit() or b.isdigit():
            return a.isdigit()
        return a < b
    return len(left["pre"]) < len(right["pre"])

# The requirement a root manifest declares for a remote dependency, from
# `swift package dump-package`, as `{"range": [lower, upper]}`, `{"exact": v}`,
# `{"branch": name}`, or `{"revision": sha}`.
def _swiftpm_manifest_requirement(entry):
    requirement = entry.get("requirement") or {}
    normalized = {"location": _swiftpm_manifest_location(entry)}
    for key in ["range", "exact", "branch", "revision"]:
        values = requirement.get(key) or []
        if not values:
            continue
        if key == "range":
            normalized["range"] = [values[0].get("lowerBound") or "", values[0].get("upperBound") or ""]
        else:
            normalized[key] = values[0]
        break
    return normalized

def _swiftpm_manifest_location(entry):
    location = entry.get("location") or {}
    for value in (location.get("remote") or []) + (location.get("local") or []):
        return value.get("urlString") or "" if type(value) == "dict" else value
    return ""

# Foundation leaves a whole component unchanged if its escapes or UTF-8 are
# invalid, rather than partially decoding it.
def _swiftpm_percent_decoded_component(component):
    result = ""
    skip = 0
    remaining = 0
    codepoint = 0
    minimum = 0
    for index in range(len(component)):
        if index < skip:
            continue
        character = component[index]
        if character != "%":
            if remaining:
                return component
            result += character
            continue
        digits = component[index + 1:index + 3].lower()
        if len(digits) != 2 or not all([digit in "0123456789abcdef" for digit in digits.elems()]):
            return component
        byte = int(digits, 16)
        skip = index + 3
        if remaining:
            if byte < 128 or byte >= 192:
                return component
            codepoint = codepoint * 64 + byte - 128
            remaining -= 1
            if not remaining:
                if codepoint < minimum or codepoint > 1114111 or (codepoint >= 55296 and codepoint <= 57343):
                    return component
                result += chr(codepoint)
        elif byte < 128:
            result += chr(byte)
        elif byte >= 194 and byte <= 244:
            remaining = 1 if byte < 224 else (2 if byte < 240 else 3)
            minimum = 128 if remaining == 1 else (2048 if remaining == 2 else 65536)
            codepoint = byte - (192 if remaining == 1 else (224 if remaining == 2 else 240))
        else:
            return component
    return component if remaining else result

# Match SwiftPM's source-location comparison, retaining the scheme and
# expanding user-relative SSH paths before discarding credentials.
def _swiftpm_canonical_location(location):
    if location.startswith("file:///"):
        return "local|" + location[len("file://"):]
    if location.startswith("/"):
        return "local|" + location
    location = location.lower().split("?")[0].split("#")[0]
    separator = location.find("://")
    scheme = ""
    if separator >= 0:
        scheme = location[:separator]
        location = location[separator + 3:]
    elif ":" in location and "/" not in location.split(":")[0] and len(location.split(":")[0]) > 1:
        scheme = "ssh"
        location = location.replace(":", "/", 1)
    if scheme == "file":
        scheme = ""
    elif scheme:
        host_end = location.find("/") if "/" in location else len(location)
        host = location[:host_end]
        if "@" in host:
            user = host[:host.rfind("@")].split(":")[0]
            location = location.replace("/~/", "/~" + user + "/", 1)
        host = host[host.rfind("@") + 1:]
        location = host.split(":")[0] + location[host_end:]
    absolute = location.startswith("/")
    location = "/".join([_swiftpm_percent_decoded_component(part) for part in location.split("/") if part])
    if absolute:
        location = "/" + location
    location = location[:-len(".git")] if location.endswith(".git") else location
    return scheme + "|" + location

# Whether Swift Package Manager accepts a pin for a requirement without
# resolving again. A pre-release only falls in a range whose bounds name a
# pre-release, and never just below a release upper bound.
def _swiftpm_pin_satisfies(pin, requirement):
    if requirement.get("location") and pin.get("location") and _swiftpm_canonical_location(pin["location"]) != _swiftpm_canonical_location(requirement["location"]):
        return False
    if "branch" in requirement:
        return pin.get("branch") == requirement["branch"]
    if "revision" in requirement:
        return (pin.get("revision") == requirement["revision"] or pin.get("requested_revision") == requirement["revision"]) and not pin.get("version")
    version = _swiftpm_parse_version(pin.get("version") or "")
    if version == None:
        return "exact" not in requirement and "range" not in requirement
    if "exact" in requirement:
        exact = _swiftpm_parse_version(requirement["exact"])
        return exact != None and exact == version
    if "range" in requirement:
        lower = _swiftpm_parse_version(requirement["range"][0])
        upper = _swiftpm_parse_version(requirement["range"][1])
        if lower == None or upper == None:
            return False
        if version["pre"]:
            if not lower["pre"] and not upper["pre"]:
                return False
            if not upper["pre"] and upper["core"] == version["core"]:
                return False
        return not _swiftpm_version_less(version, lower) and _swiftpm_version_less(version, upper)
    return True

def _swiftpm_pin_requires_network(pin):
    kind = (pin.get("kind") or "").lower()
    return kind not in ["local", "localsourcecontrol", "filesystem"]

def _swiftpm_pin_is_registry(pin):
    kind = (pin.get("kind") or "").lower()
    return kind == "registry"

def _swiftpm_registry_relative_dir(pin):
    # Swift Package Manager unpacks a registry download under
    # `.build/registry/downloads/<scope>/<name>/<version>/`. The scope and name
    # are split from the pin identity on its first `.`, and the segments keep
    # the case Package.resolved recorded so lookups stay valid on
    # case-sensitive filesystems.
    identity = pin.get("raw_identity") or pin.get("identity") or ""
    version = pin.get("version") or ""
    if not identity or not version:
        return ""
    separator = identity.find(".")
    if separator <= 0 or separator == len(identity) - 1:
        return ""
    scope = identity[:separator]
    name = identity[separator + 1:]
    return ".build/registry/downloads/" + scope + "/" + name + "/" + version

def _swiftpm_pin_token(pin):
    checksum = pin.get("checksum") or ""
    revision = pin.get("revision") or ""
    version = pin.get("version") or ""
    branch = pin.get("branch") or ""
    if checksum:
        return "checksum-" + _swiftpm_sanitize(checksum[:12])
    if revision:
        return "revision-" + _swiftpm_sanitize(revision[:12])
    if version:
        return "version-" + _swiftpm_sanitize(version)
    if branch:
        return "branch-" + _swiftpm_sanitize(branch)
    return "local"

def _swiftpm_target_name(pin):
    return "swiftpm-" + _swiftpm_sanitize(pin["identity"]) + "-" + _swiftpm_pin_token(pin)

def _swiftpm_workspace_path(path):
    if not path:
        return ""
    root = workspace_root().replace("\\", "/")
    normalized = path.replace("\\", "/")
    if "://" in normalized or normalized.startswith("git@"):
        return ""
    if normalized == ".." or normalized.startswith("../") or "/../" in normalized or normalized.endswith("/.."):
        return ""
    if normalized.startswith("./"):
        normalized = normalized[2:]
    prefix = root + "/"
    if normalized.startswith(prefix):
        return normalized[len(prefix):]
    if normalized == root or normalized.startswith("/"):
        return ""
    if len(normalized) > 2 and normalized[1] == ":":
        return ""
    return normalized

def _swiftpm_graph_target_specs(pins, graph):
    graph_nodes = _swiftpm_graph_nodes(graph)
    pins_by_identity = {}
    for pin in pins:
        pins_by_identity[pin["identity"]] = pin
        node = graph_nodes.get(pin["identity"])
        if node == None:
            fail("Swift package graph is stale relative to Package.resolved; locked package `" + pin["identity"] + "` is missing")
        pin_version = pin.get("version") or ""
        node_version = node.get("version") or ""
        if pin_version and node_version and node_version != "unspecified" and pin_version != node_version:
            fail("Swift package graph version `" + node_version + "` for `" + pin["identity"] + "` does not match Package.resolved version `" + pin_version + "`")

    combined = {}
    for identity, node in graph_nodes.items():
        pin = pins_by_identity.get(identity)
        if pin:
            combined[identity] = dict(pin)
        else:
            local_path = _swiftpm_workspace_path(node.get("location") or node.get("path") or "")
            if not local_path:
                fail("Swift package graph is stale relative to Package.resolved; package `" + identity + "` is neither locked nor a workspace-local dependency")
            combined[identity] = {
                "identity": identity,
                "kind": "localSourceControl",
                "location": local_path,
                "version": "",
                "revision": "",
                "branch": "",
                "checksum": "",
            }

    names = {}
    for identity, pin in combined.items():
        name = _swiftpm_target_name(pin)
        if name in names.values():
            fail("Swift package identities produce duplicate synthetic target `" + name + "`")
        names[identity] = name

    targets = []
    for identity in sorted(combined.keys()):
        pin = combined[identity]
        node = graph_nodes.get(identity) or {}
        deps = []
        for dependency in node.get("dependencies") or []:
            dependency_name = names.get(dependency)
            if dependency_name:
                deps.append("./" + dependency_name)
        checkout_path = _swiftpm_workspace_path(node.get("path") or "")
        targets.append({
            "name": names[identity],
            "kind": "swift_package_pin",
            "deps": deps,
            "attrs": {
                "identity": identity,
                "package_name": node.get("name") or identity,
                "source_kind": pin.get("kind") or "",
                "location": pin.get("location") or node.get("location") or "",
                "version": pin.get("version") or "",
                "revision": pin.get("revision") or "",
                "branch": pin.get("branch") or "",
                "checksum": pin.get("checksum") or "",
                "checkout_path": checkout_path,
            },
        })

    roots = []
    for node in graph.get("dependencies") or []:
        identity = (node.get("identity") or node.get("name") or "").lower()
        name = names.get(identity)
        if name and name not in roots:
            roots.append(name)
    remote_identities = []
    locked_pins = []
    for identity in sorted(combined.keys()):
        pin = combined[identity]
        locked_pins.append("\x1f".join([
            identity,
            pin.get("kind") or "",
            pin.get("location") or "",
            pin.get("version") or "",
            pin.get("revision") or "",
            pin.get("branch") or "",
            pin.get("checksum") or "",
        ]))
        if _swiftpm_pin_requires_network(pin):
            remote_identities.append(identity)
    return {
        "targets": targets,
        "roots": roots,
        "attrs": {
            "resolved_identities": sorted(combined.keys()),
            "_remote_identities": remote_identities,
            "_locked_pins": locked_pins,
        },
    }

def _swiftpm_package_file(attrs, value):
    package_path = attrs.get("package_path") or "."
    if package_path.startswith("./"):
        package_path = package_path[2:]
    if not package_path or package_path == ".":
        return value
    if package_path.endswith("/"):
        package_path = package_path[:-1]
    if value.startswith(package_path + "/"):
        return value
    return package_path + "/" + value

def _swiftpm_manifest_file(attrs):
    return _swiftpm_package_file(attrs, "Package.swift")

def _swiftpm_package_path(ctx, value):
    package = ctx["label"]["package"]
    if not value or value == ".":
        return package or "."
    if value.startswith("/") or (len(value) > 2 and value[1] == ":"):
        fail(ctx["label"]["id"] + ": Swift package paths must be workspace-relative, got `" + value + "`")
    if value.startswith("./"):
        value = value[2:]
    if value == ".." or value.startswith("../") or "/../" in value:
        fail(ctx["label"]["id"] + ": Swift package paths must stay inside the owner package, got `" + value + "`")
    if package:
        return package + "/" + value
    return value

def _swiftpm_absolute_package_path(ctx, value):
    path = _swiftpm_package_path(ctx, value)
    if path.startswith("/"):
        return path
    return workspace_root() + "/" + path

def _swiftpm_swift_executable(requested_swift, xcode_developer_dir, swiftc_path):
    if xcode_developer_dir:
        return _xctoolchain_bin(xcode_developer_dir, "swift")
    if not requested_swift or requested_swift == "swift":
        return _parent_dir(swiftc_path) + "/swift"
    swift = _resolve_host_executable(requested_swift)
    if not swift:
        fail("unable to resolve Swift executable `" + requested_swift + "`")
    return swift

def _swiftpm_compiler_tools_version(compiler):
    facts = _apple_xcode_facts() if compiler.get("toolchain") else None
    version = facts["record"]["swift_version"] if facts else host_command([compiler["swiftc_path"], "--version"], env = compiler["env"]).strip().split("version ")[1].split(" ")[0]
    core = version.split("+")[0].split("-")[0]
    if len(core.split(".")) == 2:
        version = core + ".0" + version[len(core):]
    if _swiftpm_parse_version(version) == None:
        fail("invalid Swift compiler tools version `" + version + "`")
    return version

def _swift_package_dependencies_resolver(ctx):
    attrs = ctx["attrs"]
    if attrs.get("_lazy_resolution") or not attrs.get("graph_file"):
        _diagnostic_fail("swift_package_native_solver_removed", "kind", "swift_package_dependencies no longer delegates dependency resolution or builds to SwiftPM", "Use kind = \"swift_package_workspace\" to resolve and compile Package.swift through Struo; remove legacy graph_file, vendor_path and build_flags settings")
    files = ctx["files"]
    resolved_file = _swiftpm_package_file(attrs, attrs.get("resolved_file") or "Package.resolved")
    resolved_content = files.get(resolved_file)
    if resolved_content == None:
        fail(ctx["label"]["id"] + ": resolver source `" + resolved_file + "` is missing; include it in resolver_inputs, or srcs when resolver_inputs is omitted")
    pins = _swiftpm_resolved_pins(json_decode(resolved_content))
    manifest_file = _swiftpm_manifest_file(attrs)
    manifest_content = files.get(manifest_file)
    if manifest_content == None:
        fail(ctx["label"]["id"] + ": Swift package manifest `" + manifest_file + "` is missing; include it in resolver_inputs, or srcs when resolver_inputs is omitted")

    graph_file = _swiftpm_package_file(attrs, attrs["graph_file"])
    graph_content = files.get(graph_file)
    if graph_content == None:
        fail(ctx["label"]["id"] + ": graph snapshot `" + graph_file + "` is missing; include it in resolver_inputs, or srcs when resolver_inputs is omitted")
    graph_snapshot = json_decode(graph_content)
    if graph_snapshot.get("struo_manifest") == None:
        fail(ctx["label"]["id"] + ": Swift package graph snapshot `" + graph_file + "` has no manifest binding")
    if graph_snapshot["struo_manifest"] != manifest_content:
        fail(ctx["label"]["id"] + ": Swift package graph snapshot `" + graph_file + "` is stale relative to `" + manifest_file + "`")
    if graph_snapshot.get("struo_resolved") == None:
        fail(ctx["label"]["id"] + ": Swift package graph snapshot `" + graph_file + "` has no resolved-file binding")
    if graph_snapshot["struo_resolved"] != resolved_content:
        fail(ctx["label"]["id"] + ": Swift package graph snapshot `" + graph_file + "` is stale relative to `" + resolved_file + "`")
    expected_inputs = _resolver_snapshot_inputs(files, [graph_file])
    if graph_snapshot.get("struo_inputs") != expected_inputs:
        fail(ctx["label"]["id"] + ": Swift package graph snapshot `" + graph_file + "` input binding does not match resolver_inputs")
    return _swiftpm_graph_target_specs(pins, graph_snapshot)

def _swift_package_pin_impl(ctx):
    attrs = ctx["attr"]
    dependencies = []
    for dep in ctx["deps"]:
        if dep.get("swift_package_pin"):
            dependencies.append(dep.get("identity") or dep.get("label_id"))
    return {
        "label_id": ctx["label"]["id"],
        "swift_package_pin": True,
        "identity": attrs["identity"],
        "package_name": attrs.get("package_name") or attrs["identity"],
        "source_kind": attrs.get("source_kind") or "",
        "location": attrs.get("location") or "",
        "version": attrs.get("version") or "",
        "revision": attrs.get("revision") or "",
        "branch": attrs.get("branch") or "",
        "checksum": attrs.get("checksum") or "",
        "checkout_path": attrs.get("checkout_path") or "",
        "dependency_identities": dependencies,
    }

def _swift_package_dependencies_impl(ctx):
    _diagnostic_fail("swift_package_native_solver_removed", "kind", "swift_package_dependencies no longer delegates dependency resolution or builds to SwiftPM", "Use kind = \"swift_package_workspace\" to resolve and compile Package.swift through Struo; remove legacy graph_file, vendor_path and build_flags settings")

swift_macro = target_kind(
    docs = "Compiles a macOS Swift compiler-plugin executable that consumers load at compile time.",
    impl = _swift_macro_impl,
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("minimum_os", "string", docs = "Minimum macOS version for the host plugin"),
        attr("module_name", "string", docs = "Compiled module name. Defaults to the target name", configurable = False),
        attr("swift_flags", "list<string>", default = "[]", docs = "Extra Swift compiler flags"),
        attr("explicit_modules", "bool", default = "false", docs = "Discover and cache compiler module dependencies as individual build actions."),
        attr("dependency_check", "string", default = "off", docs = "Use error to reject undeclared imports during explicit module builds; off preserves native compatibility.", configurable = False, allowed_values = ["off", "error"]),
        attr("_declared_deps", "list<string>", docs = "Resolver-owned dependency declarations before import inference.", configurable = False),
        attr("xcode_developer_dir", "string", docs = "Pin a specific Xcode by overriding `DEVELOPER_DIR`. Folded into the action cache key"),
    ],
    deps = [
        dep("deps", ["apple_linkable", "apple_generated_files"], "Libraries and generated sources used to compile the plugin"),
    ],
    providers = ["apple_swift_plugin"],
    verbs = [
        verb("build", ["default", "plugin_executable", "swiftmodule"]),
    ],
    examples = [
        example(
            "swift-macro-minimal",
            name = "Minimal Swift macro plugin",
            use_when = "You want a host-loaded Swift compiler plugin target that a library can depend on.",
        ),
    ],
)

swift_package_dependencies = target_kind(
    docs = "Legacy read-only importer for checked-in locked graph snapshots. Native graph discovery and delegated builds are removed. Use swift_package_workspace to resolve and compile Package.swift through Struo; existing builds fail with an explicit migration diagnostic.",
    attrs = [
        attr("package_path", "string", default = ".", docs = "Package-relative directory containing Package.swift and Package.resolved.", configurable = False),
        attr("resolved_file", "string", default = "Package.resolved", docs = "Resolver source containing the Swift package lock graph, relative to package_path.", configurable = False),
        attr("resolver_inputs", "list<string>", default = "[]", docs = "Package-relative text globs supplied to the resolver. Defaults to srcs when empty or omitted; use this to exclude vendored source and binary files from graph loading.", configurable = False),
        attr("graph_file", "string", docs = "Checked-in legacy JSON graph snapshot relative to package_path, with exact struo_manifest, struo_resolved and struo_inputs bindings. Required for read-only inspection; never invokes SwiftPM. Builds remain unsupported.", configurable = False),
        attr("vendor_path", "string", docs = "Legacy compatibility field. Native vendor-tree builds are no longer supported.", configurable = False),
        attr("allow_network", "bool", default = "false", docs = "Legacy compatibility field. Does not enable native resolution or delegated builds.", configurable = False),
        attr("products", "list<string>", default = "[]", docs = "Legacy compatibility field. No Apple linker products are emitted.", configurable = False),
        attr("platform", "string", default = "macos", docs = "Legacy compatibility field. No package build is executed.", configurable = False),
        attr("minimum_os", "string", default = "13.0", docs = "Legacy compatibility field. No build triple is selected.", configurable = False),
        attr("sdk_variant", "string", default = "simulator", docs = "Legacy compatibility field. No SDK is selected.", configurable = False),
        attr("arch", "string", docs = "Legacy compatibility field. No architecture is selected.", configurable = False),
        attr("configuration", "string", default = "release", docs = "Legacy compatibility field. No package build is executed.", configurable = False),
        attr("swift", "string", default = "swift", docs = "Legacy compatibility field. No Swift executable is invoked.", configurable = False),
        attr("xcode_developer_dir", "string", docs = "Legacy compatibility field. No Xcode toolchain is selected.", configurable = False),
        attr("build_flags", "list<string>", default = "[]", docs = "Legacy compatibility field. No native build command is executed.", configurable = False),
        attr("alwayslink", "bool", default = "false", docs = "Legacy compatibility field. No linker provider is emitted."),
        attr("sdk_frameworks", "list<string>", default = "[]", docs = "Legacy compatibility field. No linker provider is emitted."),
        attr("weak_sdk_frameworks", "list<string>", default = "[]", docs = "Legacy compatibility field. No linker provider is emitted."),
        attr("sdk_dylibs", "list<string>", default = "[]", docs = "Legacy compatibility field. No linker provider is emitted."),
        attr("linkopts", "list<string>", default = "[]", docs = "Legacy compatibility field. No linker provider is emitted."),
        attr("resolved_identities", "list<string>", default = "[]", docs = "Synthetic package identities populated by the resolver.", configurable = False),
        attr("_remote_identities", "list<string>", default = "[]", docs = "Remote package identities imported for read-only inspection.", configurable = False),
        attr("_locked_pins", "list<string>", default = "[]", docs = "Immutable package state imported for read-only inspection.", configurable = False),
        attr("_lazy_resolution", "bool", default = "false", docs = "Legacy lazy-native-resolution marker. True fails with an explicit migration diagnostic.", configurable = False),
    ],
    deps = [
        dep("deps", ["swift_package_pin"], "Locked direct package dependencies emitted by the resolver."),
    ],
    providers = ["swift_package_dependencies", "apple_linkable", "apple_module"],
    verbs = [verb("build", ["default", "binary", "swiftmodule"])],
    resolver = _swift_package_dependencies_resolver,
    impl = _swift_package_dependencies_impl,
    source_references = [
        source_reference(
            "swift-package-manager",
            "ResolvedPackagesStore",
            "https://github.com/swiftlang/swift-package-manager/blob/main/Sources/PackageGraph/ResolvedPackagesStore.swift",
            "Defines the Package.resolved schemas and locked package state imported by this target kind.",
        ),
        source_reference(
            "swift-package-manager",
            "ShowDependencies",
            "https://github.com/swiftlang/swift-package-manager/blob/main/Sources/Commands/PackageCommands/ShowDependencies.swift",
            "Defines the legacy snapshot format accepted for read-only inspection. Struo does not invoke the command.",
        ),
    ],
    examples = [
        example(
            "swift-package-dependencies-minimal",
            name = "Legacy Swift package snapshot",
            use_when = "Use this when inspecting a checked-in legacy Swift package graph without building it.",
        ),
    ],
)

swift_package_pin = target_kind(
    docs = "Synthetic identity used for read-only inspection of legacy locked Swift package snapshots. New builds use swift_package_workspace instead of declaring pins directly.",
    attrs = [
        attr("identity", "string", required = True, docs = "Canonical lowercase Swift package identity.", configurable = False),
        attr("package_name", "string", docs = "Package display name from the resolved graph.", configurable = False),
        attr("source_kind", "string", docs = "Swift package source kind, such as remoteSourceControl, registry, or localSourceControl.", configurable = False),
        attr("location", "string", docs = "Locked registry, source control, or local package location.", configurable = False),
        attr("version", "string", docs = "Locked semantic version when present.", configurable = False),
        attr("revision", "string", docs = "Locked source control revision when present.", configurable = False),
        attr("branch", "string", docs = "Locked source control branch when present.", configurable = False),
        attr("checksum", "string", docs = "Locked registry checksum when present.", configurable = False),
        attr("checkout_path", "string", docs = "Workspace-relative checkout path reported by Swift Package Manager.", configurable = False),
    ],
    deps = [dep("deps", ["swift_package_pin"], "Locked transitive Swift package dependencies.")],
    providers = ["swift_package_pin"],
    verbs = [verb("build", [])],
    impl = _swift_package_pin_impl,
    source_references = [
        source_reference(
            "swift-package-manager",
            "ResolvedPackagesStore",
            "https://github.com/swiftlang/swift-package-manager/blob/main/Sources/PackageGraph/ResolvedPackagesStore.swift",
            "Defines the locked identity, version, revision, branch, and checksum represented by this synthetic target.",
        ),
    ],
    examples = [
        example(
            "swift-package-dependencies-minimal",
            name = "Resolved Swift package pin",
            use_when = "Use this when inspecting the synthetic locked package identity emitted by Swift package dependency resolution.",
            path = "examples/swift-package-dependencies-minimal",
        ),
    ],
)

_ARTIFACT_TOOL_ROLE = dep("artifact_tools", ["artifact"], "Build-host package roots used only by the shell phase that binds them.")

apple_resource_bundle = target_kind(
    docs = "Processes files into a named Apple resource bundle and propagates that bundle to the top-level application.",
    impl = _apple_resource_bundle_target_impl,
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("prepackage_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after linking and before resource packaging.", configurable = False),
        attr("prebuild_actions", "list<string>", default = "[]", docs = "Ordered serialized build preparation actions that run before resource processing.", configurable = False),
        attr("postbuild_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after product assembly and before final signing. Undeclared side effects require cache bypass.", configurable = False),
        attr("platform", "string", required = True, docs = "Apple platform such as ios, macos, tvos, watchos, or visionos", configurable = False),
        attr("minimum_os", "string", docs = "Minimum supported operating system version"),
        attr("sdk_variant", "string", default = "\"simulator\"", docs = "`simulator` or `device` software development kit selection. Ignored on macOS", configurable = False),
        attr("bundle_name", "string", docs = "Bundle name. The `.bundle` suffix is added when omitted", configurable = False),
        attr("bundle_id", "string", docs = "Bundle identifier written to generated metadata", configurable = False),
        attr("resources", "list<string>", default = "[]", docs = "Files and directory roots processed into the bundle"),
        attr("_literal_resources", "bool", docs = "Resolver-owned marker that resource entries are literal paths, not globs", configurable = False),
        attr("structured_resources", "list<string>", default = "[]", docs = "Resource directory roots whose own basename is preserved inside the bundle"),
        attr("xcode_developer_dir", "string", docs = "Pin a specific Xcode by overriding `DEVELOPER_DIR`. Folded into the action cache key"),
    ],
    deps = [
        dep("deps", ["apple_resource"], "Resource bundles nested in this bundle or propagated alongside it"),
        _ARTIFACT_TOOL_ROLE,
    ],
    providers = ["apple_resource"],
    verbs = [verb("build", ["default", "bundle"])],
    source_references = [
        source_reference(
            "rules-apple",
            "apple_resource_bundle",
            "https://github.com/bazelbuild/rules_apple/blob/master/apple/internal/resource_rules/apple_resource_bundle.bzl",
            "Defines the resource bundle propagation model mirrored by this target kind.",
        ),
    ],
    examples = [
        example(
            "apple-resource-bundle-minimal",
            name = "Apple resource bundle",
            use_when = "You want to package resources independently and propagate them to an application.",
            path = "examples/apple-resource-bundle-minimal",
        ),
    ],
)

_APPLE_XCODE_COMPILER_ATTRS = _DEPENDENCY_INVENTORY_ATTRS + [
    attr("_xcode_xcframework_search_inputs", "map<string,string>", docs = "Resolver-owned compiler search paths mapped to their selected XCFramework bundle.", configurable = False),
    attr("_xcode_product_modulemaps", "map<string,map<string,string>>", docs = "Resolver-owned compiler flag indices mapped to native module-map producer references, keyed by flag attribute.", configurable = False),
]

_APPLE_XCODE_MODULEMAP_PRODUCTS = dep("modulemap_products", ["apple_linkable"], "Native Xcode framework products providing explicit compiler module maps without adding link dependencies")

apple_library = target_kind(
    docs = "Compiles Swift, Objective-C, C, and C++ sources into a linkable Apple module.",
    impl = _apple_library_impl,
    attrs = _APPLE_XCODE_COMPILER_ATTRS + [
        attr("_xcode_provides_product_modulemap", "bool", docs = "Resolver-owned marker exposing this product's Clang interface to compiler-only consumers.", configurable = False),
        attr("prepackage_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after linking and before resource packaging.", configurable = False),
        attr("postbuild_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after product assembly and before final signing. Undeclared side effects require cache bypass.", configurable = False),
        attr("platform", "string", required = True, docs = "Apple platform such as ios, macos, tvos, watchos, or visionos", configurable = False),
        attr("minimum_os", "string", docs = "Minimum supported OS version (deployment target)"),
        attr("target_sdk_version", "string", docs = "Build-time SDK version baked into the triple. Defaults to `minimum_os`"),
        attr("module_name", "string", docs = "Compiled module name. Defaults to the target name", configurable = False),
        attr("headers", "list<string>", default = "[]", docs = "Public or private C-family headers compiled with this target"),
        attr("exported_headers", "list<string>", default = "[]", docs = "Headers made available to dependent targets"),
        attr("exported_header_dirs", "list<string>", default = "[]", docs = "Header search directories made available to dependent targets"),
        attr("private_header_dirs", "list<string>", default = "[]", docs = "Header search directories used only while compiling this target"),
        attr("_xcode_header_input_dirs", "list<string>", docs = "Resolver-owned directories scanned for header inputs without adding compiler search paths.", configurable = False),
        attr("private_headers", "list<string>", default = "[]", docs = "Private header files required while compiling this target"),
        attr("project_quote_headers", "list<string>", default = "[]", docs = "Workspace-relative project headers available by basename to quoted includes", configurable = False),
        attr("project_quote_headers_clang_only", "bool", default = "false", docs = "Omit the project header map from the Swift compiler", configurable = False),
        attr("resources", "list<string>", default = "[]", docs = "Files and directory roots placed in this library's propagated resource bundle"),
        attr("structured_resources", "list<string>", default = "[]", docs = "Resource directory roots whose own basename is preserved inside the propagated bundle"),
        attr("resource_bundle_name", "string", docs = "Name of the propagated resource bundle. The `.bundle` suffix is added when omitted", configurable = False),
        attr("resource_bundle_id", "string", docs = "Bundle identifier written to the propagated resource bundle metadata", configurable = False),
        attr("sdk_frameworks", "list<string>", default = "[]", docs = "Apple SDK frameworks linked by name, such as UIKit or Foundation"),
        attr("weak_sdk_frameworks", "list<string>", default = "[]", docs = "Apple SDK frameworks linked weakly"),
        attr("sdk_dylibs", "list<string>", default = "[]", docs = "Apple SDK dynamic libraries linked by name"),
        attr("linkopts", "list<string>", default = "[]", docs = "Extra linker flags, propagated transitively to consumers"),
        attr("_xcode_batch_swift_framework", "bool", docs = "Resolver-owned marker for batch compilation of native Swift targets.", configurable = False),
        attr("swift_flags", "list<string>", default = "[]", docs = "Extra Swift compiler flags"),
        attr("explicit_modules", "bool", default = "false", docs = "Discover and cache compiler module dependencies as individual build actions."),
        attr("dependency_check", "string", default = "off", docs = "Use error to reject undeclared imports during explicit module builds; off preserves native compatibility.", configurable = False, allowed_values = ["off", "error"]),
        attr("_declared_deps", "list<string>", docs = "Resolver-owned dependency declarations before import inference.", configurable = False),
        attr("_xcode_inferred_xcframeworks", "list<string>", docs = "Resolver-owned XCFramework modules discovered through imports rather than linked by the target.", configurable = False),
        attr("binary_swift_plugins", "list<string>", default = "[]", docs = "Prebuilt Swift macro executables in `<executable>#<module>` form", configurable = False),
        attr("clang_flags", "list<string>", default = "[]", docs = "Extra Clang compiler flags"),
        attr("_xcode_clang_warning_flags", "map<string,string>", default = "{}", docs = "Resolver-owned Xcode warning flags, encoded as JSON lists keyed by Clang language", configurable = False),
        attr("per_source_clang_flags", "map<string,string>", default = "{}", docs = "[JavaScript Object Notation (JSON)](https://www.json.org/json-en.html)-encoded Clang flag lists keyed by source path", configurable = False),
        attr("per_source_language", "map<string,string>", default = "{}", docs = "Clang language (`c`, `objective-c`, `c++` or `objective-c++`) keyed by source path, overriding the language its extension implies", configurable = False),
        attr("defines", "list<string>", default = "[]", docs = "`-D` conditions shared by Swift and Clang for compatibility"),
        attr("swift_defines", "list<string>", default = "[]", docs = "Swift conditional compilation conditions"),
        attr("clang_defines", "list<string>", default = "[]", docs = "C-family preprocessor definitions"),
        attr("enable_testing", "bool", default = "false", docs = "Compile Swift with testability enabled for dependent tests"),
        attr("swift_testing", "bool", default = "false", docs = "Compile sources that import the Swift Testing framework"),
        attr("xctest_support", "bool", default = "false", docs = "Compile sources that import the XCTest framework"),
        attr("_xcode_generated_test_imports", "bool", docs = "Resolver-owned testing search paths for script-generated Swift.", configurable = False),
        attr("library_evolution", "bool", default = "false", docs = "Emit stable Swift module interfaces for binary compatibility"),
        attr("emit_dsym", "bool", default = "false", docs = "Emit DWARF debug info so downstream target kinds can extract a `.dSYM` bundle"),
        attr("sdk_variant", "string", default = "\"simulator\"", docs = "`simulator` or `device` SDK selection. Ignored on macOS (always uses macosx)", configurable = False),
        attr("archs", "list<string>", default = "[]", docs = "Target architectures (`arm64`, `x86_64`, `arm64e`, `arm64_32`). Empty defaults to arm64 for iOS device builds on Linux and the host arch otherwise; multi-arch fans out per-arch compiles and combines them with `lipo`", configurable = False),
        attr("mac_catalyst", "bool", default = "false", docs = "Build the iOSMac (Mac Catalyst) variant. Requires `platform = macos`; rewrites the triple to `<arch>-apple-ios<minOS>-macabi`", configurable = False),
        attr("xcode_developer_dir", "string", docs = "Pin Xcode's Developer directory on macOS or an xtool Darwin SDK's Developer directory on Linux. Linux defaults to the registered darwin Swift SDK; the selection contributes to action cache identity."),
        attr("alwayslink", "bool", default = "false", docs = "Hint to downstream linker target kinds to force-load this archive (`-Wl,-force_load`)"),
        attr("exported_deps", "list<string>", default = "[]", docs = "Target IDs from `deps` whose module interface flows through to consumers' compile path"),
        attr("bridging_header", "string", docs = "ObjC bridging header that lets Swift sources see ObjC symbols (`-import-objc-header`)"),
        attr("prefix_header", "string", docs = "Prefix header included before every C-family source"),
        attr("prebuild_actions", "list<string>", default = "[]", docs = "Ordered serialized build preparation actions that run before compilation.", configurable = False),
        attr("enable_modules", "bool", default = "false", docs = "Emit a `module.modulemap` for `exported_headers` and pass `-fmodules` to Clang so consumers can `import` the module instead of #importing each header"),
        attr("modulemap", "string", docs = "Authored Clang module map retained instead of synthesizing an umbrella module map"),
        attr("modulemap_headers", "list<string>", default = "[]", docs = "Headers named by the authored module map, including private explicit submodules"),
        attr("auxiliary_modulemaps", "list<string>", default = "[]", docs = "Additional Clang module maps referenced by this module's public Swift interface"),
    ],
    deps = [
        dep("deps", ["apple_linkable", "apple_resource", "apple_swift_plugin", "native_linkable", "apple_generated_files"], "Libraries, frameworks, resources, native linkables, Swift compiler plugins, or generated package files consumed by this library"),
        dep("build_tools", ["apple_executable"], "Host executables used at build time, not linked into the product"),
        _APPLE_XCODE_MODULEMAP_PRODUCTS,
        _ARTIFACT_TOOL_ROLE,
    ],
    providers = ["apple_linkable", "apple_module"],
    verbs = [
        verb("build", ["default", "binary", "swiftmodule", "generated_sources"]),
    ],
    examples = [
        example(
            "apple-library-minimal",
            name = "Minimal Apple library",
            use_when = "You want a Swift static library targeting iOS or macOS with no extra resources or mixed-language sources.",
        ),
        example(
            "apple-library-with-objc",
            name = "Apple library with mixed Swift and Objective-C",
            use_when = "Your library exposes Swift APIs that call into an existing Objective-C codebase through a bridging header.",
        ),
    ],
)

apple_system_module = target_kind(
    docs = "Exposes an authored Clang system module map and its link requirements to Apple consumers without compiling an archive.",
    impl = _apple_system_module_impl,
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("modulemap", "string", required = True, docs = "Path to the authored Clang module map, relative to the target directory", configurable = False),
        attr("headers", "list<string>", default = "[]", docs = "Headers referenced by the module map and tracked as compiler inputs"),
        attr("header_dirs", "list<string>", default = "[]", docs = "Additional header search directories exported to dependent targets"),
        attr("sdk_dylibs", "list<string>", default = "[]", docs = "System libraries linked by dependent Apple binaries"),
        attr("linkopts", "list<string>", default = "[]", docs = "Additional linker flags propagated to dependent Apple binaries"),
    ],
    providers = ["apple_linkable", "apple_module"],
    verbs = [verb("build", ["default", "modulemap"])],
    examples = [
        example(
            "apple-system-module-minimal",
            name = "Minimal Apple system module",
            use_when = "You want to expose a Clang module map and its system-library linkage to an Apple target without compiling a wrapper archive.",
            platforms = ["macos"],
        ),
    ],
)

def _apple_prebuilt_inventory(ctx, bundle):
    return _dependency_inventory_record(ctx, "apple-prebuilt.v1", "apple-binary", _basename(bundle), source = "path:" + bundle, complete = False)

def _apple_prebuilt_inventory_resolver(ctx):
    if ctx["attr"].get("_dependency_inventory") or ctx["attr"].get("_dependency_inventories"):
        return {}
    return {"attrs": {"_dependency_inventory": _apple_prebuilt_inventory(ctx, _configured_attr(ctx, "bundle", ""))}}

apple_xcframework_import = target_kind(
    docs = "Selects a platform and architecture slice from a prebuilt XCFramework and exposes its framework or static library to Apple targets.",
    impl = _apple_xcframework_import_impl,
    resolver = _apple_prebuilt_inventory_resolver,
    resolver_metadata_only = True,
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("bundle", "string", required = True, docs = "Workspace-relative `.xcframework` bundle or extracted archive containing one XCFramework"),
        attr("platform", "string", required = True, docs = "Apple platform whose slice is imported", configurable = False),
        attr("sdk_variant", "string", default = "\"simulator\"", docs = "`simulator` or `device` slice selection", configurable = False),
        attr("arch", "string", docs = "Target architecture. Defaults to the execution host architecture.", configurable = False),
        attr("module_name", "string", docs = "Framework or Clang module name. Defaults to the selected framework bundle name or static library module map", configurable = False),
    ],
    deps = [dep("deps", ["artifact", "apple_framework"], "Archive artifact that materializes the XCFramework before this target is analysed, and the prebuilt frameworks whose modules its Swift interfaces import.")],
    providers = ["apple_linkable", "apple_framework", "apple_bundle"],
    verbs = [verb("build", ["default", "framework"])],
    examples = [
        example(
            "apple-xcframework-import-minimal",
            name = "Minimal XCFramework import",
            use_when = "You want to link a prebuilt XCFramework for a selected Apple platform and architecture.",
        ),
    ],
)

apple_artifact_bundle_import = target_kind(
    docs = "Selects the variant of a Swift Package Manager static library artifact bundle that matches the destination triple and exposes its library, headers, and module map to Apple targets.",
    impl = _apple_artifact_bundle_import_impl,
    resolver = _apple_prebuilt_inventory_resolver,
    resolver_metadata_only = True,
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("bundle", "string", required = True, docs = "Workspace-relative `.artifactbundle` directory with `info.json`, or a directory that contains exactly one such bundle, such as an extracted archive"),
        attr("platform", "string", required = True, docs = "Apple platform whose variant is imported", configurable = False),
        attr("sdk_variant", "string", default = "\"simulator\"", docs = "`simulator` or `device` variant selection. Ignored on macOS", configurable = False),
        attr("arch", "string", docs = "Target architecture. Defaults to the execution host architecture.", configurable = False),
        attr("module_name", "string", docs = "Clang module name. Defaults to the module declared by the variant's module map", configurable = False),
    ],
    deps = [dep("deps", ["artifact"], "Optional checksum-pinned archive artifact that materializes the artifact bundle before this target is analysed.", max_count = 1)],
    providers = ["apple_linkable", "apple_framework", "apple_bundle"],
    verbs = [verb("build", ["default", "framework"])],
    examples = [
        example(
            "apple-artifact-bundle-import-minimal",
            name = "Minimal artifact bundle import",
            use_when = "You want to link a prebuilt Swift Package Manager static library artifact bundle for a selected Apple platform and architecture.",
            platforms = ["macos"],
        ),
    ],
)

apple_framework = target_kind(
    docs = "Builds a dynamic Apple framework bundle (`Foo.framework/Foo` dylib) with module metadata and resources.",
    impl = _apple_framework_impl,
    accepts_ready_dependencies = True,
    attrs = _APPLE_XCODE_COMPILER_ATTRS + [
        attr("_xcode_provides_product_modulemap", "bool", docs = "Resolver-owned marker exposing this product's Clang interface to compiler-only consumers.", configurable = False),
        attr("prepackage_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after linking and before resource packaging.", configurable = False),
        attr("postbuild_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after product assembly and before final signing. Undeclared side effects require cache bypass.", configurable = False),
        attr("platform", "string", required = True, docs = "Apple platform for the framework", configurable = False),
        attr("minimum_os", "string", docs = "Minimum supported OS version"),
        attr("target_sdk_version", "string", docs = "Build-time SDK version baked into the triple. Defaults to `minimum_os`"),
        attr("sdk_variant", "string", default = "\"simulator\"", docs = "`simulator` or `device` SDK selection. Ignored on macOS", configurable = False),
        attr("xcode_developer_dir", "string", docs = "Pin Xcode's Developer directory on macOS or an xtool Darwin SDK's Developer directory on Linux. Linux defaults to the registered darwin Swift SDK; the selection contributes to action cache identity."),
        attr("bundle_id", "string", docs = "Framework bundle identifier"),
        attr("product_name", "string", docs = "Framework product name. Defaults to the target name", configurable = False),
        attr("module_name", "string", docs = "Swift module name. Defaults to `product_name`"),
        attr("swift_objc_header_name", "string", docs = "Public Objective-C interface header for a Swift-only framework. Defaults to `<module_name>-Swift.h`. An empty string omits the header."),
        attr("headers", "list<string>", default = "[]", docs = "Headers packaged with the framework"),
        attr("exported_headers", "list<string>", default = "[]", docs = "Headers exported to downstream consumers"),
        attr("exported_header_dirs", "list<string>", default = "[]", docs = "Header search directories made available to dependent targets"),
        attr("private_header_dirs", "list<string>", default = "[]", docs = "Header search directories used only while compiling this target"),
        attr("_xcode_header_input_dirs", "list<string>", docs = "Resolver-owned directories scanned for header inputs without adding compiler search paths.", configurable = False),
        attr("private_headers", "list<string>", default = "[]", docs = "Private header files required while compiling this target"),
        attr("project_quote_headers", "list<string>", default = "[]", docs = "Workspace-relative project headers available by basename to quoted includes", configurable = False),
        attr("project_quote_headers_clang_only", "bool", default = "false", docs = "Omit the project header map from the Swift compiler", configurable = False),
        attr("resources", "list<string>", default = "[]", docs = "Resource glob patterns bundled into the framework"),
        attr("_literal_resources", "bool", docs = "Resolver-owned marker that resource entries are literal paths, not globs", configurable = False),
        attr("structured_resources", "list<string>", default = "[]", docs = "Resource directory roots whose own basename is preserved inside the framework"),
        attr("asset_catalogs", "list<string>", default = "[]", docs = "Asset catalog paths compiled into the framework bundle"),
        attr("privacy_manifest", "string", docs = "Privacy manifest placed in the framework bundle"),
        attr("metal_flags", "list<string>", default = "[]", docs = "Metal compiler flags applied to every `.metal` source"),
        attr("metal_library_name", "string", default = "\"default\"", docs = "Base name of the Metal library compiled from the `.metal` sources (`METAL_LIBRARY_FILE_BASE`)"),
        attr("metal_header_dirs", "list<string>", default = "[]", docs = "Directories the `.metal` sources include headers from (`MTL_HEADER_SEARCH_PATHS`); their headers become compile inputs"),
        attr("sdk_frameworks", "list<string>", default = "[]", docs = "Apple SDK frameworks linked by name"),
        attr("weak_sdk_frameworks", "list<string>", default = "[]", docs = "Apple SDK frameworks linked weakly"),
        attr("sdk_dylibs", "list<string>", default = "[]", docs = "Apple SDK dynamic libraries linked by name"),
        attr("linkopts", "list<string>", default = "[]", docs = "Extra linker flags"),
        attr("_local_linkopts", "list<string>", default = "[]", docs = "Resolver-owned framework link flags that are not propagated to consumers.", configurable = False),
        attr("_xcode_batch_swift_framework", "bool", docs = "Resolver-owned marker for batch compilation of native Swift targets.", configurable = False),
        attr("_xcode_linker_response", "map<string,list<string>>", docs = "Resolver-owned unexpanded linker flags and surrounding options.", configurable = False),
        attr("_xcode_omit_link_stub", "bool", docs = "Resolver-owned marker for frameworks whose dependents link the binary because the project turns intermediate text-based stubs off.", configurable = False),
        attr("_xcode_package_wrapper", "bool", docs = "Resolver-owned marker for a source-free framework linking Swift package products.", configurable = False),
        attr("swift_flags", "list<string>", default = "[]", docs = "Extra Swift compiler flags"),
        attr("explicit_modules", "bool", default = "false", docs = "Discover and cache compiler module dependencies as individual build actions."),
        attr("dependency_check", "string", default = "off", docs = "Use error to reject undeclared imports during explicit module builds; off preserves native compatibility.", configurable = False, allowed_values = ["off", "error"]),
        attr("_declared_deps", "list<string>", docs = "Resolver-owned dependency declarations before import inference.", configurable = False),
        attr("_xcode_inferred_xcframeworks", "list<string>", docs = "Resolver-owned XCFramework modules discovered through imports rather than linked by the target.", configurable = False),
        attr("binary_swift_plugins", "list<string>", default = "[]", docs = "Prebuilt Swift macro executables in `<executable>#<module>` form", configurable = False),
        attr("clang_flags", "list<string>", default = "[]", docs = "Extra Clang compiler flags"),
        attr("_xcode_clang_warning_flags", "map<string,string>", default = "{}", docs = "Resolver-owned Xcode warning flags, encoded as JSON lists keyed by Clang language", configurable = False),
        attr("per_source_clang_flags", "map<string,string>", default = "{}", docs = "[JavaScript Object Notation (JSON)](https://www.json.org/json-en.html)-encoded Clang flag lists keyed by source path", configurable = False),
        attr("per_source_language", "map<string,string>", default = "{}", docs = "Clang language (`c`, `objective-c`, `c++` or `objective-c++`) keyed by source path, overriding the language its extension implies", configurable = False),
        attr("defines", "list<string>", default = "[]", docs = "Conditional compilation definitions shared by Swift and Clang for compatibility"),
        attr("swift_defines", "list<string>", default = "[]", docs = "Swift conditional compilation conditions"),
        attr("clang_defines", "list<string>", default = "[]", docs = "C-family preprocessor definitions"),
        attr("enable_testing", "bool", default = "false", docs = "Compile Swift with testability enabled for dependent tests"),
        attr("swift_testing", "bool", default = "false", docs = "Compile sources that import the Swift Testing framework"),
        attr("xctest_support", "bool", default = "false", docs = "Compile sources that import the XCTest framework"),
        attr("_xcode_generated_test_imports", "bool", docs = "Resolver-owned testing search paths for script-generated Swift.", configurable = False),
        attr("library_evolution", "bool", default = "false", docs = "Emit stable Swift module interfaces for binary compatibility"),
        attr("emit_dsym", "bool", default = "false", docs = "Emit debug information for symbol bundles"),
        attr("archs", "list<string>", default = "[]", docs = "Target architectures. Empty defaults to the execution host architecture", configurable = False),
        attr("mac_catalyst", "bool", default = "false", docs = "Build the iOSMac variant for Mac Catalyst", configurable = False),
        attr("alwayslink", "bool", default = "false", docs = "Force-load this target's archive into the dynamic framework link"),
        attr("exported_deps", "list<string>", default = "[]", docs = "Dependency target identifiers whose module interfaces flow to consumers"),
        attr("bridging_header", "string", docs = "Objective-C bridging header used by Swift sources"),
        attr("prefix_header", "string", docs = "Prefix header included before every C-family source"),
        attr("prebuild_actions", "list<string>", default = "[]", docs = "Ordered serialized build preparation actions that run before compilation", configurable = False),
        attr("enable_modules", "bool", default = "false", docs = "Emit and consume a Clang module map for exported headers"),
        attr("modulemap", "string", docs = "Authored Clang module map retained in the framework"),
        attr("modulemap_headers", "list<string>", default = "[]", docs = "Headers named by the authored module map, including private explicit submodules"),
        attr("auxiliary_modulemaps", "list<string>", default = "[]", docs = "Additional Clang module maps referenced by this framework's public Swift interface"),
    ],
    deps = [
        dep("deps", ["apple_linkable", "apple_resource", "apple_swift_plugin", "native_linkable"], "Libraries, resources, native linkables, or Swift compiler plugins linked or embedded by the framework"),
        dep("build_tools", ["apple_executable"], "Host executables used at build time, not linked into the product"),
        _APPLE_XCODE_MODULEMAP_PRODUCTS,
        _ARTIFACT_TOOL_ROLE,
    ],
    providers = ["apple_linkable", "apple_framework", "apple_bundle"],
    verbs = [
        verb("build", ["default", "framework", "dsyms", "swiftmodule"]),
    ],
    examples = [
        example(
            "apple-framework-minimal",
            name = "Minimal Apple framework",
            use_when = "You want a Swift dynamic framework bundle that can be embedded by an application.",
        ),
    ],
)

def _apple_executable_impl(ctx):
    # A command-line tool target: one Mach-O executable with no `.app`
    # bundle around it, no Info.plist, ad-hoc codesigned in place. The
    # Swift compile and link is a slimmed-down copy of the application
    # path (same swiftc invocation, same dependency walk, same framework
    # and archive wiring) minus every bundle-time step that only makes
    # sense inside a `.app` (asset catalogs, Info.plist, entitlements).
    # Framework dependencies are copied into `Frameworks/` next to the
    # executable and reached via an `@executable_path/Frameworks` rpath;
    # dependency resource bundles land directly next to the executable
    # so `Bundle.module` in a linked library resolves at runtime.
    attrs = _resolve_attrs(ctx, ctx["attr"], ctx["label"]["id"], ["product_name"])
    platform = attrs["platform"]
    minimum_os = attrs.get("minimum_os") or "13.0"
    target_sdk_version = attrs.get("target_sdk_version") or minimum_os
    sdk_variant = attrs.get("sdk_variant") or "simulator"
    xcode_developer_dir = attrs.get("xcode_developer_dir") or ""
    host_build = attrs.get("_xcode_host_build") or False
    macro_modules = attrs.get("_xcode_macro_modules") or []
    if host_build and _apple_execution_os() != "macos":
        fail(ctx["label"]["id"] + ": Xcode host-build tools require macOS execution")
    incompatible_deps = attrs.get("_xcode_incompatible_host_deps") or []
    if incompatible_deps:
        fail(ctx["label"]["id"] + ": Xcode host-build tools require macOS link dependencies; configure a macOS variant for " + ", ".join(incompatible_deps))
    product_name = attrs.get("product_name") or ctx["label"]["name"]
    module_name = _apple_swift_module_name(attrs.get("module_name") or product_name)
    sdk_frameworks_attr = attrs.get("sdk_frameworks") or []
    weak_sdk_frameworks = attrs.get("weak_sdk_frameworks") or []
    sdk_dylibs_attr = attrs.get("sdk_dylibs") or []
    linkopts = attrs.get("linkopts") or []
    defines = attrs.get("defines") or []
    swift_defines = _unique(defines + (attrs.get("swift_defines") or []))
    clang_defines = _unique(defines + (attrs.get("clang_defines") or []))
    swift_flags = _apple_xcode_compiler_flags(ctx, attrs, "swift_flags")
    bridging_header = attrs.get("bridging_header") or ""
    # The target's own header search directories and header files are
    # collected the same way `apple_application` does: an exported or
    # private header directory becomes a `-Xcc -I` on the Swift compile
    # (so the bridging header can reach headers found only through those
    # settings) and every header it contains is declared as an input so
    # the action cache invalidates when they change.
    own_header_dirs = []
    for header_dir in (attrs.get("exported_header_dirs") or []) + (attrs.get("private_header_dirs") or []):
        resolved_header_dir = _package_relative(ctx, header_dir)
        absolute_header_dir = resolved_header_dir if resolved_header_dir.startswith("/") else workspace_root() + "/" + resolved_header_dir
        if resolved_header_dir and host_path_exists(absolute_header_dir) and resolved_header_dir not in own_header_dirs:
            own_header_dirs.append(resolved_header_dir)
    own_header_files, _ = _apple_private_header_inputs(ctx, attrs, own_header_dirs)
    project_quote_map, project_header_inputs = _apple_project_quote_map(ctx, attrs)
    swift_quote_map = "" if attrs.get("project_quote_headers_clang_only") else project_quote_map
    own_header_dirs = [_apple_compile_header_dir(ctx, header_dir) for header_dir in own_header_dirs]

    generated_srcs = _apple_run_prebuild_actions(ctx, attrs)
    all_srcs = _unique(glob(ctx["srcs"]) + _apple_declared_source_paths(ctx) + generated_srcs)
    swift_srcs = _filter_swift_sources(all_srcs)
    c_srcs = _filter_c_sources(all_srcs)
    if not swift_srcs and not c_srcs:
        fail(ctx["label"]["id"] + ": apple_executable requires Swift or C sources")
    if (swift_srcs and c_srcs) or _filter_objc_sources(all_srcs) or _filter_cxx_sources(all_srcs) or _filter_assembly_sources(all_srcs) or [src for src in c_srcs if _apple_clang_language(attrs, src, "c") != "c"]:
        fail(ctx["label"]["id"] + ": apple_executable supports Swift-only or C-only tools; move mixed-language code into an apple_library dependency")

    arch = _apple_default_arch(platform, sdk_variant)
    compiler = _resolve_swiftc(platform, sdk_variant, xcode_developer_dir) if swift_srcs else _resolve_clang(platform, sdk_variant, xcode_developer_dir)
    triple = _apple_triple(platform, target_sdk_version, sdk_variant, arch, False)
    presentation = _apple_action_metadata(triple, platform, sdk_variant, arch, "build-tool" if host_build else "product")
    executable = declare_output(product_name)
    compile_module_cache = ctx["build_dir"] + "/ModuleCache/Compile"

    if ctx["verb"] == "run":
        if _apple_execution_os() == "linux":
            fail(ctx["label"]["id"] + ": Apple executables cannot run on Linux; build the target and run it on its destination platform")
        run_dir = ctx["build_dir"] + "/run"
        run_record = run_dir + "/run.json"
        run_log = run_dir + "/run.log"
        prepare_path(run_dir, kind = "directory", identifier = "apple_executable_run_dir:" + ctx["label"]["id"])
        # Command-line tools run directly from their built path; no simulator
        # boot required. The wrapper captures stdout+stderr into a log and
        # emits a small JSON record for struo run consumers.
        script = "set -e; exec > " + _shell_quote(run_log) + " 2>&1;\n"
        script += "\"" + executable + "\"\n"
        script += "status=$?\n"
        script += "printf '{\"exit\":%s}\\n' \"$status\" > " + _shell_quote(run_record) + "\n"
        script += "exit \"$status\"\n"
        run_action(
            display_name = "Run executable · " + ctx["label"]["name"],
            argv = [host_which("sh"), "-c", script],
            outputs = [run_dir, run_record, run_log],
            env = compiler["env"], requires_toolchain = _apple_requires(compiler),
            cacheable = False,
            toolchain_identity = "struo.apple.executable.run.v1\x00" + compiler["identity"],
            identifier = "apple_executable_run_" + product_name,
        )
        return {
            "label_id": ctx["label"]["id"],
            "target_kind": "apple_executable",
            "executable_path": executable,
            "platform": platform,
            "sdk_variant": sdk_variant,
            "xcode_developer_dir": xcode_developer_dir,
            "product_name": product_name,
        }

    deps = _apple_native_deps(ctx)
    _validate_apple_native_deps(deps, ctx["label"]["id"])
    (
        compile_swiftmodule_dirs,
        compile_header_dirs,
        dep_modulemaps,
        dep_hmaps,
        dep_archives,
        framework_search_dirs,
        framework_module_names,
        dep_framework_files,
        dep_sdk_frameworks,
        dep_sdk_dylibs,
        dep_linkopts,
        dep_vfs_overlays,
        plugin_dylibs,
        plugin_executables,
    ) = _collect_dep_compile_inputs(deps, ctx["build_dir"])
    compile_swiftmodule_inputs = _apple_collect_swiftmodule_inputs(deps)
    alwayslink_archives = _apple_collect_alwayslink_archives(deps)

    has_main_source = False
    for src in swift_srcs:
        if _basename(src) == "main.swift":
            has_main_source = True
            break

    if swift_srcs:
        argv = list(compiler["argv"]) + ["-module-name", module_name]
    else:
        argv = [compiler["clang_path"], "-isysroot", compiler["sdk_path"]]
    argv.extend([
        "-target",
        triple,
    ] + ([] if attrs.get("_omit_default_runpath") else _apple_default_runpath_flags("@executable_path/Frameworks", linkopts + dep_linkopts)) + [
        "-o",
        executable,
    ])
    if swift_srcs:
        argv.extend(["-module-cache-path", compile_module_cache])
    argv.extend(_apple_reproducible_link_flags())
    if swift_srcs and attrs.get("swift_parse_as_library", not has_main_source):
        # A tool without `main.swift` uses `@main` or an entry-point
        # attribute, which requires library parsing so the compiler does
        # not expect top-level statements.
        argv.append("-parse-as-library")
    if swift_srcs:
        if bridging_header:
            argv.extend(["-import-objc-header", _apple_external_input(ctx, _package_relative(ctx, bridging_header))])
        for d in compile_swiftmodule_dirs:
            argv.extend(["-I", d])
        argv.extend(_apple_header_search_flags(compile_header_dirs + own_header_dirs, dep_hmaps, swift = True, quote_map = swift_quote_map))
        for mmap in dep_modulemaps:
            argv.extend(["-Xcc", "-fmodule-map-file=" + mmap])
        for overlay in dep_vfs_overlays:
            argv.extend(["-Xcc", "-ivfsoverlay", "-Xcc", overlay])
    for d in framework_search_dirs:
        argv.extend(["-F", d])
    if swift_srcs:
        _apple_disable_static_framework_autolinking(argv, _apple_collect_link_framework_bundles(deps), deps)
    for fw in framework_module_names:
        argv.extend(["-framework", fw])
    for fw in sdk_frameworks_attr:
        argv.extend(["-framework", fw])
    for fw in dep_sdk_frameworks:
        if fw not in sdk_frameworks_attr:
            argv.extend(["-framework", fw])
    for fw in weak_sdk_frameworks:
        _apple_append_weak_framework(argv, fw)
    sdk_link_flags = ["-l" + dy for dy in sdk_dylibs_attr + [dy for dy in dep_sdk_dylibs if dy not in sdk_dylibs_attr]]
    executable_linkopts = _apple_unique_linkopts(linkopts + dep_linkopts)
    if c_srcs:
        root = workspace_root().rstrip("/") + "/"
        c_linkopts = []
        for opt in executable_linkopts:
            parts = opt[4:].split(",") if opt.startswith("-Wl,") else [opt]
            for part in parts:
                if part == "-filelist":
                    fail(ctx["label"]["id"] + ": C executable links require explicit object inputs instead of -filelist")
                normalized = part[len(root):] if part.startswith(root) else part
                if opt.startswith("-Wl,"):
                    c_linkopts.append("-Xlinker")
                c_linkopts.append(normalized)
        executable_linkopts = _apple_mixed_framework_linkopts(c_linkopts, framework_search_dirs, dep_archives, dep_framework_files)
    link_flags = sdk_link_flags + ["-fprofile-instr-generate" if c_srcs and opt == "-profile-generate" else opt for opt in executable_linkopts]
    argv.extend(link_flags)
    if swift_srcs:
        _apple_add_swift_plugin_args(argv, plugin_dylibs, plugin_executables)
        for define in swift_defines:
            argv.extend(["-D", define])
        for define in clang_defines:
            argv.extend(["-Xcc", "-D" + define])
        argv.extend(_apple_swift_link_flags(swift_flags) + swift_srcs)
    _apple_append_archives(argv, dep_archives, alwayslink_archives)
    profile_runtime = _apple_clang_profile_runtime(platform, sdk_variant, xcode_developer_dir)
    if profile_runtime:
        argv.append(profile_runtime)

    swift_inputs = list(swift_srcs)
    if bridging_header:
        bridging_header_path = _apple_external_input(ctx, _package_relative(ctx, bridging_header))
        if bridging_header_path not in swift_inputs:
            swift_inputs.append(bridging_header_path)
    for mmap in dep_modulemaps:
        if mmap not in swift_inputs:
            swift_inputs.append(mmap)
    for hmap in dep_hmaps:
        if hmap not in swift_inputs:
            swift_inputs.append(hmap)
    for header in own_header_files + (project_header_inputs if swift_quote_map else []):
        if header not in swift_inputs:
            swift_inputs.append(header)
    for ar in dep_archives:
        if ar not in swift_inputs:
            swift_inputs.append(ar)
    for swiftmodule_input in _apple_swiftmodule_inputs_for_arch(compile_swiftmodule_inputs, arch):
        if swiftmodule_input not in swift_inputs:
            swift_inputs.append(swiftmodule_input)
    for f in dep_framework_files:
        if f not in swift_inputs:
            swift_inputs.append(f)
    for overlay in dep_vfs_overlays:
        if overlay not in swift_inputs:
            swift_inputs.append(overlay)
    for plugin_input in _apple_swift_plugin_inputs(plugin_dylibs, plugin_executables):
        if plugin_input not in swift_inputs:
            swift_inputs.append(plugin_input)
    if swift_srcs:
        for path in _apple_link_option_inputs(link_flags, swift_flags):
            if path not in swift_inputs:
                swift_inputs.append(path)
        _apple_swift_action(ctx, attrs, compiler, deps,
            argv = argv,
            inputs = swift_inputs,
            outputs = [executable],
            resources = {"memory_bytes": 4 * 1024 * 1024 * 1024},
            env = compiler["env"],
            toolchain_identity = compiler["identity"],
            identifier = "apple_executable_compile_" + product_name,
            display_name = "Compile Swift executable · " + product_name,
            presentation = presentation,
            source_files = _action_source_files(swift_inputs),
        )
    else:
        compile_args = [compiler["clang_path"], "-x", "c", "-c", "-isysroot", compiler["sdk_path"], "-target", triple] + _apple_clang_debug_prefix_flags()
        argv.extend(attrs.get("_xcode_clang_link_flags") or [])
        generated_headers = _filter_by_extensions(generated_srcs, [".h", ".hh", ".hpp", ".hxx", ".inc", ".inl", ".ipp", ".tpp", ".def"])
        compile_args.extend(_apple_header_search_flags(_unique(compile_header_dirs + own_header_dirs + [_parent_dir(path) for path in generated_headers]), dep_hmaps, quote_map = project_quote_map))
        compile_args.extend(["-D" + define for define in clang_defines])
        compile_args.extend(json_decode((attrs.get("_xcode_clang_warning_flags") or {}).get("c") or "[]"))
        compile_args.extend([flag for flag in _apple_xcode_compiler_flags(ctx, attrs, "clang_flags") if not flag.startswith("-std=c++")])
        for d in framework_search_dirs:
            compile_args.extend(["-F", d])
        for overlay in dep_vfs_overlays:
            compile_args.extend(["-ivfsoverlay", overlay])
        prefix_header = _apple_external_input(ctx, _package_relative(ctx, attrs["prefix_header"])) if attrs.get("prefix_header") else ""
        if prefix_header:
            compile_args.extend(["-include", prefix_header])
        clang_framework_files = _apple_clang_framework_inputs(deps, dep_framework_files)
        compile_inputs = _unique(own_header_files + project_header_inputs + generated_headers + dep_hmaps + clang_framework_files + dep_vfs_overlays + ([prefix_header] if prefix_header else []))
        objects = []
        for index, src in enumerate(c_srcs):
            obj = declare_output("Objects/" + str(index) + ".o")
            source_flags = attrs.get("per_source_clang_flags") or {}
            relative = src[len(ctx["label"]["package"]) + 1:] if ctx["label"]["package"] and src.startswith(ctx["label"]["package"] + "/") else src
            flags = json_decode(source_flags.get(relative) or source_flags.get(src) or "[]")
            run_action(
                argv = compile_args + flags + [src, "-o", obj],
                cacheable = not attrs.get("_untracked_header_links"),
                inputs = [src] + compile_inputs + _apple_sdk_inputs(),
                outputs = [obj],
                env = compiler["env"], requires_toolchain = _apple_requires(compiler),
                toolchain_identity = compiler["identity"],
                display_name = "Compile " + src,
                presentation = presentation,
                source_files = _action_source_files([src]),
                depends_on_prior_actions = False,
            )
            objects.append(obj)
        run_action(
            argv = argv + objects,
            inputs = _unique(objects + dep_archives + dep_framework_files + _apple_link_option_inputs(link_flags)) + _apple_sdk_inputs(),
            outputs = [executable],
            env = compiler["env"], requires_toolchain = _apple_requires(compiler),
            toolchain_identity = compiler["identity"],
            display_name = "Link C executable · " + product_name,
            presentation = presentation,
            depends_on_prior_actions = False,
        )

    prepackage_outputs = _apple_run_prepackage_actions(ctx, attrs, [executable])

    codesign = _resolve_codesign(xcode_developer_dir)
    codesign_argv = _apple_codesign_argv(codesign, executable)

    # Stage dependencies next to the executable. The default runpath matches
    # the framework directory, and the resource layout supports Bundle.module.
    embedded_frameworks = _apple_embed_framework_bundles(
        ctx,
        _apple_collect_runtime_framework_bundles(deps),
        "",
        "Frameworks",
        codesign,
        "apple_executable_embed",
    )
    embedded_resource_bundles = _apple_embed_resource_bundles(
        ctx,
        deps,
        "",
        codesign,
        "apple_executable_embed_resource",
    )

    script_outputs = _unique(prepackage_outputs + _apple_run_postbuild_actions(ctx, attrs, _unique([executable] + embedded_frameworks["files"] + embedded_resource_bundles["files"] + prepackage_outputs)))
    run_action(
        display_name = "Sign executable · " + ctx["label"]["name"],
        source_files = _action_source_files(_unique([executable] + script_outputs)),
        argv = codesign_argv,
        inputs = _unique([executable] + script_outputs) + _apple_sdk_inputs(),
        outputs = [executable],
        env = codesign["env"], requires_toolchain = _apple_requires(codesign),
        toolchain_identity = codesign["identity"],
        identifier = "apple_executable_codesign_" + product_name,
    )

    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "apple_executable",
        "transitive_plugin_dylibs": plugin_dylibs,
        "transitive_plugin_executables": _unique(plugin_executables + ([executable + "#" + ",".join(macro_modules)] if macro_modules else [])),
        "transitive_plugin_resource_inputs": _collect_transitive(deps, "transitive_plugin_resource_inputs", embedded_frameworks["files"] + embedded_resource_bundles["files"] if macro_modules else []),
        "executable_path": executable,
        "module_name": module_name,
        "executable_files": _unique([executable] + embedded_frameworks["files"] + embedded_resource_bundles["files"] + script_outputs),
        "executable_runtime_bundles": embedded_frameworks["paths"] + embedded_resource_bundles["paths"],
        "host_link_archives": dep_archives,
        "platform": platform,
        "sdk_variant": sdk_variant,
        "xcode_developer_dir": xcode_developer_dir,
        "product_name": product_name,
        "transitive_swiftmodule_dirs": [],
        "transitive_swiftmodule_inputs": [],
        "transitive_exported_header_dirs": _unique(own_header_dirs + compile_header_dirs),
        "transitive_modulemaps": dep_modulemaps,
        "transitive_hmaps": dep_hmaps,
        "transitive_generated_headers": [],
        "transitive_framework_search_dirs": framework_search_dirs,
        "transitive_framework_files": dep_framework_files,
        "transitive_vfs_overlays": dep_vfs_overlays,
    }

apple_executable = target_kind(
    docs = "Builds a Swift-only or C-only Apple command-line tool: a Mach-O executable without an `.app` wrapper, ad-hoc codesigned in place. Xcode command-line tools and host-build tools lower into this kind. Frameworks and resource bundles are staged next to the binary.",
    impl = _apple_executable_impl,
    attrs = _APPLE_XCODE_COMPILER_ATTRS + [
        attr("prepackage_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after linking and before resource packaging.", configurable = False),
        attr("postbuild_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after product assembly and before final signing. Undeclared side effects require cache bypass.", configurable = False),
        attr("platform", "string", required = True, docs = "Apple platform for the executable", configurable = False),
        attr("_xcode_host_build", "bool", default = "false", docs = "Resolver-owned marker for Xcode host-build executables.", configurable = False),
        attr("_xcode_incompatible_host_deps", "list<string>", default = "[]", docs = "Resolver-owned Xcode host-build dependencies that do not target macOS.", configurable = False),
        attr("_xcode_macro_modules", "list<string>", default = "[]", docs = "Resolver-owned names of Swift macro modules implemented by this host executable.", configurable = False),
        attr("minimum_os", "string", docs = "Minimum supported OS version"),
        attr("target_sdk_version", "string", docs = "Build-time SDK version baked into the triple. Defaults to `minimum_os`"),
        attr("sdk_variant", "string", default = "\"simulator\"", docs = "`simulator` or `device` SDK selection. Ignored on macOS", configurable = False),
        attr("xcode_developer_dir", "string", docs = "Pin Xcode's Developer directory on macOS or an xtool Darwin SDK's Developer directory on Linux. Linux defaults to the registered darwin Swift SDK; the selection contributes to action cache identity."),
        attr("product_name", "string", docs = "Executable product name. Defaults to the target name", configurable = False),
        attr("module_name", "string", docs = "Swift module name. Defaults to the product name", configurable = False),
        attr("sdk_frameworks", "list<string>", default = "[]", docs = "Apple SDK frameworks linked by name"),
        attr("weak_sdk_frameworks", "list<string>", default = "[]", docs = "Apple SDK frameworks linked weakly"),
        attr("sdk_dylibs", "list<string>", default = "[]", docs = "Apple SDK dynamic libraries linked by name"),
        attr("linkopts", "list<string>", default = "[]", docs = "Extra linker flags"),
        attr("_xcode_clang_link_flags", "list<string>", docs = "Resolver-owned native optimization flags applied only when Clang links the product.", configurable = False),
        attr("_omit_default_runpath", "bool", default = "false", docs = "Resolver-owned marker to omit the implicit framework runpath.", configurable = False),
        attr("swift_flags", "list<string>", default = "[]", docs = "Extra Swift compiler flags"),
        attr("swift_parse_as_library", "bool", docs = "Override Swift entry-point parsing. Defaults to library parsing when no main.swift is present.", configurable = False),
        attr("explicit_modules", "bool", default = "false", docs = "Discover and cache compiler module dependencies as individual build actions."),
        attr("dependency_check", "string", default = "off", docs = "Use error to reject undeclared imports during explicit module builds; off preserves native compatibility.", configurable = False, allowed_values = ["off", "error"]),
        attr("_declared_deps", "list<string>", docs = "Resolver-owned dependency declarations before import inference.", configurable = False),
        attr("_xcode_inferred_xcframeworks", "list<string>", docs = "Resolver-owned XCFramework modules discovered through imports rather than linked by the target.", configurable = False),
        attr("binary_swift_plugins", "list<string>", default = "[]", docs = "Prebuilt Swift macro executables in `<executable>#<module>` form", configurable = False),
        attr("clang_flags", "list<string>", default = "[]", docs = "Extra Clang compiler flags for C sources"),
        attr("_xcode_clang_warning_flags", "map<string,string>", default = "{}", docs = "Resolver-owned Xcode warning flags, encoded as JSON lists keyed by Clang language", configurable = False),
        attr("per_source_clang_flags", "map<string,string>", default = "{}", docs = "JSON-encoded Clang compiler flag lists keyed by source path"),
        attr("per_source_language", "map<string,string>", default = "{}", docs = "Clang language overrides keyed by source path; C-only tools accept `c`"),
        attr("defines", "list<string>", default = "[]", docs = "Conditional compilation definitions shared by Swift and Clang for compatibility"),
        attr("swift_defines", "list<string>", default = "[]", docs = "Swift conditional compilation conditions"),
        attr("clang_defines", "list<string>", default = "[]", docs = "C-family preprocessor definitions"),
        attr("bridging_header", "string", docs = "ObjC bridging header imported into every Swift source"),
        attr("prefix_header", "string", docs = "Prefix header included before every C source"),
        attr("exported_header_dirs", "list<string>", default = "[]", docs = "Header search directories exported by the executable target"),
        attr("private_header_dirs", "list<string>", default = "[]", docs = "Private header search directories used while compiling the executable"),
        attr("_xcode_header_input_dirs", "list<string>", docs = "Resolver-owned directories scanned for header inputs without adding compiler search paths.", configurable = False),
        attr("private_headers", "list<string>", default = "[]", docs = "Private header files required while compiling the executable"),
        attr("project_quote_headers", "list<string>", default = "[]", docs = "Workspace-relative project headers available by basename to quoted includes", configurable = False),
        attr("project_quote_headers_clang_only", "bool", default = "false", docs = "Omit the project header map from the Swift compiler", configurable = False),
        attr("enable_testing", "bool", default = "false", docs = "Compile Swift with testability enabled"),
        attr("prebuild_actions", "list<string>", default = "[]", docs = "Ordered serialized build preparation actions that run before compilation.", configurable = False),
    ],
    deps = [
        dep("deps", ["apple_linkable", "apple_framework", "apple_swift_plugin", "native_linkable"], "Libraries, frameworks, native linkables, and Swift compiler plugins consumed by the executable"),
        dep("build_tools", ["apple_executable"], "Host executables used at build time, not linked into the product"),
        _APPLE_XCODE_MODULEMAP_PRODUCTS,
        _ARTIFACT_TOOL_ROLE,
    ],
    providers = ["apple_executable"],
    verbs = [
        verb("build", ["default"]),
        verb("run", ["default"], ["default"]),
    ],
    examples = [
        example(
            "apple-executable-minimal",
            name = "Minimal macOS command-line tool",
            use_when = "You want a Swift-only command-line tool target compiled and codesigned by Struo, without an application bundle wrapping the binary.",
        ),
    ],
)

apple_application = target_kind(
    docs = "Builds a signed Apple application bundle (`Foo.app`) or app extension (`Foo.appex`). Signing is ad hoc by default; `signing = \"development\"` signs a device build with a development identity and provisioning profile, embeds the profile, and derives entitlements from it. Embedded frameworks and resource bundles are signed with the same identity before the bundle; extension dependencies sign themselves and are embedded in the host's PlugIns directory before signing. macOS uses Contents/MacOS, Contents/Resources, and Contents/Frameworks; other platforms use a flat bundle. Distribution signing and notarization belong in a separate credential-isolated workflow operating on a copy of the bundle.",
    impl = _apple_application_impl,
    attrs = _APPLE_XCODE_COMPILER_ATTRS + [
        attr("prepackage_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after linking and before resource packaging.", configurable = False),
        attr("postbuild_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after product assembly and before final signing. Undeclared side effects require cache bypass.", configurable = False),
        attr("platform", "string", required = True, docs = "Apple platform for the application", configurable = False),
        attr("bundle_id", "string", required = True, docs = "Application bundle identifier"),
        attr("minimum_os", "string", docs = "Minimum supported OS version"),
        attr("target_sdk_version", "string", docs = "Build-time SDK version baked into the triple. Defaults to `minimum_os`"),
        attr("sdk_variant", "string", default = "\"simulator\"", docs = "`simulator` or `device` SDK selection. Ignored on macOS", configurable = False),
        attr("xcode_developer_dir", "string", docs = "Pin Xcode's Developer directory on macOS or an xtool Darwin SDK's Developer directory on Linux. Linux defaults to the registered darwin Swift SDK; the selection contributes to action cache identity."),
        attr("families", "list<string>", default = "[]", docs = "Supported device families written to `UIDeviceFamily`: iphone, ipad, tv, watch, vision, or mac. Defaults to the platform's family, with iphone for iOS"),
        attr("device_type", "string", docs = "Simulator device type `struo run` uses, as listed by `xcrun simctl list devicetypes`, such as `iPad Air 11-inch (M2)`. Defaults to the best existing simulator for the platform"),
        attr("os_version", "string", docs = "Simulator runtime version `struo run` uses, as listed by `xcrun simctl list runtimes`, such as `18.2`. Defaults to any runtime at least `minimum_os`"),
        attr("product_name", "string", docs = "Application product name. Defaults to the target name", configurable = False),
        attr("module_name", "string", docs = "Swift module name. Defaults to the product name", configurable = False),
        attr("resources", "list<string>", default = "[]", docs = "Resource and asset catalog glob patterns"),
        attr("_literal_resources", "bool", docs = "Resolver-owned marker that resource entries are literal paths, not globs", configurable = False),
        attr("structured_resources", "list<string>", default = "[]", docs = "Resource directory roots whose own basename is preserved inside the application bundle"),
        attr("asset_catalogs", "list<string>", default = "[]", docs = "Asset catalog paths compiled into the application bundle"),
        attr("info_plist", "string", docs = "Info.plist template path"),
        attr("info_plist_substitutions", "map<string,string>", default = "{}", docs = "Values substituted into the generated Info.plist"),
        attr("info_plist_entries", "map<string,string>", default = "{}", docs = "Info.plist keys, each a JSON value: a string, boolean, number, array, or object. They are merged into the generated or `info_plist` property list: a scalar replaces the existing value, an array appends missing items, and an object merges one level deep"),
        attr("build_version", "string", docs = "`CFBundleVersion`. Replaces the `info_plist` value when set. A generated Info.plist uses `1` when unset and omits the key when empty"),
        attr("short_version_string", "string", docs = "`CFBundleShortVersionString`. Replaces the `info_plist` value when set. A generated Info.plist uses `1.0` when unset and omits the key when empty"),
        attr("entitlements", "string", docs = "Entitlements plist path"),
        attr("development_team", "string", docs = "Apple development team identifier used to derive simulator application identity; with `signing = \"development\"` it must match the provisioning profile team", configurable = False),
        attr("provisioning_profile", "string", docs = "Development provisioning profile path (`.mobileprovision`, or `.provisionprofile` on macOS) for `signing = \"development\"`. It is embedded in the bundle, its team and application identifier must match `bundle_id`, and every requested entitlement must be granted by it"),
        attr("signing_identity", "string", docs = "Development signing identity for `signing = \"development\"`: a `.p12`/`.pfx` or PEM file holding the certificate and private key, signed with rcodesign on any host, or on macOS a keychain identity name or SHA-1 fingerprint, resolved to its fingerprint and signed with codesign. Key files are read by the signing action in place; their digest partitions the cache, and their contents never become action inputs, outputs, arguments or environment"),
        attr("signing_identity_password_file", "string", docs = "File holding the password of a `.p12`/`.pfx` `signing_identity`, required for those identities; use an empty file for a key without a password. Passed to the signer by path and excluded from cache identity", configurable = False),
        attr("signing", "string", default = "ad_hoc", docs = "`ad_hoc` signs without an identity; `development` signs a device build with `signing_identity` and `provisioning_profile`", allowed_values = ["ad_hoc", "development"]),
        attr("sdk_frameworks", "list<string>", default = "[]", docs = "Apple SDK frameworks linked by name"),
        attr("weak_sdk_frameworks", "list<string>", default = "[]", docs = "Apple SDK frameworks linked weakly"),
        attr("sdk_dylibs", "list<string>", default = "[]", docs = "Apple SDK dynamic libraries linked by name"),
        attr("linkopts", "list<string>", default = "[]", docs = "Extra linker flags"),
        attr("_xcode_batch_swift_framework", "bool", docs = "Resolver-owned marker for batch compilation of native Swift targets.", configurable = False),
        attr("_xcode_swift_debug_default", "string", docs = "Resolver-owned Swift debug setting for a native Xcode application.", configurable = False),
        attr("_xcode_unlinked_frameworks", "list<string>", docs = "Resolver-owned framework dependencies the application embeds without linking.", configurable = False),
        attr("_xcode_clang_link_flags", "list<string>", docs = "Resolver-owned native optimization flags applied only when Clang links the product.", configurable = False),
        attr("_omit_default_runpath", "bool", default = "false", docs = "Resolver-owned marker to omit the implicit framework runpath.", configurable = False),
        attr("swift_flags", "list<string>", default = "[]", docs = "Extra Swift compiler flags"),
        attr("explicit_modules", "bool", default = "false", docs = "Discover and cache compiler module dependencies as individual build actions."),
        attr("dependency_check", "string", default = "off", docs = "Use error to reject undeclared imports during explicit module builds; off preserves native compatibility.", configurable = False, allowed_values = ["off", "error"]),
        attr("_declared_deps", "list<string>", docs = "Resolver-owned dependency declarations before import inference.", configurable = False),
        attr("_xcode_inferred_xcframeworks", "list<string>", docs = "Resolver-owned XCFramework modules discovered through imports rather than linked by the target.", configurable = False),
        attr("binary_swift_plugins", "list<string>", default = "[]", docs = "Prebuilt Swift macro executables in `<executable>#<module>` form", configurable = False),
        attr("clang_flags", "list<string>", default = "[]", docs = "Extra Clang compiler flags applied to C, C++, Objective-C, and Objective-C++ sources"),
        attr("_xcode_clang_warning_flags", "map<string,string>", default = "{}", docs = "Resolver-owned Xcode warning flags, encoded as JSON lists keyed by Clang language", configurable = False),
        attr("per_source_clang_flags", "map<string,string>", default = "{}", docs = "JSON-encoded Clang compiler flag lists keyed by source path"),
        attr("per_source_language", "map<string,string>", default = "{}", docs = "Clang language (`c`, `objective-c`, `c++` or `objective-c++`) keyed by source path, overriding the language its extension implies"),
        attr("defines", "list<string>", default = "[]", docs = "Conditional compilation definitions shared by Swift and Clang for compatibility"),
        attr("swift_defines", "list<string>", default = "[]", docs = "Swift conditional compilation conditions"),
        attr("clang_defines", "list<string>", default = "[]", docs = "C-family preprocessor definitions"),
        attr("exported_header_dirs", "list<string>", default = "[]", docs = "Header search directories exported by the application target"),
        attr("private_header_dirs", "list<string>", default = "[]", docs = "Private header search directories used while compiling the application"),
        attr("_xcode_header_input_dirs", "list<string>", docs = "Resolver-owned directories scanned for header inputs without adding compiler search paths.", configurable = False),
        attr("private_headers", "list<string>", default = "[]", docs = "Private header files required while compiling the application"),
        attr("project_quote_headers", "list<string>", default = "[]", docs = "Workspace-relative project headers available by basename to quoted includes", configurable = False),
        attr("project_quote_headers_clang_only", "bool", default = "false", docs = "Omit the project header map from the Swift compiler", configurable = False),
        attr("bridging_header", "string", docs = "ObjC bridging header imported into every Swift source (`-import-objc-header`), letting them see ObjC symbols and any frameworks the header imports"),
        attr("prefix_header", "string", docs = "Prefix header included before every C-family source"),
        attr("entitlements_substitutions", "map<string,string>", default = "{}", docs = "Build-setting values substituted into `$(NAME)` or `${NAME}` placeholders before signing", configurable = False),
        attr("prebuild_actions", "list<string>", default = "[]", docs = "Ordered serialized build preparation actions that run before compilation.", configurable = False),
        attr("application_extension", "bool", default = "false", docs = "Build a .appex bundle entered through NSExtensionMain and compiled against the app-extension-safe API surface; application dependencies embed it in PlugIns"),
        attr("system_extension", "bool", default = "false", docs = "Build a macOS .systemextension bundle with a normal executable entry point"),
        attr("system_extensions", "list<string>", default = "[]", docs = "Direct system extension dependencies to embed in Contents/Library/SystemExtensions before signing", configurable = False),
        attr("watch_applications", "list<string>", default = "[]", docs = "References to direct watchOS application dependencies to copy into this iOS application's Watch directory before signing", configurable = False),
        attr("_frameworks_without_embedded_headers", "list<string>", default = "[]", docs = "Resolver-owned dependency references and bundle basenames whose embed copy omits the build interfaces.", configurable = False),
        attr("asset_catalogs", "list<string>", default = "[]", docs = "Asset catalogs (`.xcassets`) compiled into the bundle's `Assets.car` and used to generate type-safe `ImageResource`/`ColorResource` accessors"),
        attr("app_icon", "string", docs = "Asset catalog app-icon set name (`ASSETCATALOG_COMPILER_APPICON_NAME`) compiled into the app icon"),
        attr("accent_color", "string", docs = "Asset catalog color set name (`ASSETCATALOG_COMPILER_GLOBAL_ACCENT_COLOR_NAME`) used as the app's global accent color"),
        attr("alternate_app_icons", "list<string>", default = "[]", docs = "Asset catalog app-icon set names (`ASSETCATALOG_COMPILER_ALTERNATE_APPICON_NAMES`) compiled as alternate app icons"),
        attr("include_all_app_icons", "bool", default = "false", docs = "Compile every app-icon set in the asset catalogs, with those other than `app_icon` as alternate icons (`ASSETCATALOG_COMPILER_INCLUDE_ALL_APPICON_ASSETS`)"),
        attr("metal_flags", "list<string>", default = "[]", docs = "Metal compiler flags applied to every `.metal` source"),
        attr("metal_library_name", "string", default = "\"default\"", docs = "Base name of the Metal library compiled from the `.metal` sources (`METAL_LIBRARY_FILE_BASE`)"),
        attr("metal_header_dirs", "list<string>", default = "[]", docs = "Directories the `.metal` sources include headers from (`MTL_HEADER_SEARCH_PATHS`); their headers become compile inputs"),
        attr("asset_symbols", "bool", default = "true", docs = "Generate Swift asset symbols from `asset_catalogs` (`ASSETCATALOG_COMPILER_GENERATE_ASSET_SYMBOLS`)"),
        attr("asset_symbol_extensions", "bool", docs = "Generate framework extensions for Swift asset symbols; when omitted, preserve the asset compiler's default"),
        attr("enable_testing", "bool", default = "false", docs = "Compile Swift with testability enabled so hosted test bundles can `@testable import` the application module"),
    ],
    deps = [
        dep("deps", ["apple_linkable", "apple_framework", "apple_resource", "apple_application", "apple_swift_plugin", "native_linkable", "apple_generated_files"], "Libraries, frameworks, resources, application extensions, native linkables, Swift compiler plugins, and generated package files embedded in the app"),
        dep("build_tools", ["apple_executable"], "Host executables used at build time, not linked into the product"),
        _APPLE_XCODE_MODULEMAP_PRODUCTS,
        _ARTIFACT_TOOL_ROLE,
    ],
    providers = ["apple_application", "apple_bundle", "struo_artifact_info"],
    verbs = [
        verb("build", ["default", "bundle", "dsyms"]),
        verb("run", ["default"], ["bundle"]),
        verb("artifact", ["default", "artifact"]),
    ],
    examples = [
        example(
            "apple-application-minimal",
            name = "Minimal iOS application",
            use_when = "You want the smallest viable iOS app target wired into a Struo workspace.",
        ),
        example(
            "apple-application-macos",
            name = "Runnable macOS application",
            use_when = "You want a native macOS app bundle with resources, ad-hoc signing, and host launch through struo run; copy the bundle for separate Developer ID signing and notarization.",
            platforms = ["macos"],
        ),
        example(
            "apple-application-linux",
            name = "iOS application cross-compiled on Linux",
            use_when = "You have Swift, an xtool Darwin SDK and rcodesign on Linux and want an iOS device application linked with a reusable Swift library.",
            platforms = ["linux"],
        ),
        example(
            "native-mobile-shared-code-e2e",
            name = "Apple app with shared native code",
            use_when = "Use this when an Apple app should embed a Kotlin/Native framework and link a Rust static library.",
        ),
    ],
)

apple_thinned_package = target_kind(
    docs = "Produces an ad-hoc signed, device-specific application archive for Apple application size analysis.",
    impl = _apple_thinned_package_impl,
    attrs = [
        attr(
            "device_model",
            "string",
            required = True,
            docs = "One Apple device model identifier, such as `iPhone17,1`",
            configurable = False,
            disallowed_values = ["", "all"],
        ),
    ],
    deps = [
        dep(
            "deps",
            ["apple_application"],
            "Exactly one device application to thin and package",
            min_count = 1,
            max_count = 1,
        ),
    ],
    providers = ["apple_thinned_package"],
    verbs = [
        verb("build", ["default", "ipas", "manifest"]),
    ],
    source_references = [
        source_reference(
            "Sentry",
            "Apple application size analysis",
            "https://docs.sentry.io/platforms/apple/guides/ios/size-analysis/#app-thinning",
            "Confirm that device-specific application archives should be created before upload.",
        ),
        source_reference(
            "Apple",
            "Reducing your app's size",
            "https://developer.apple.com/documentation/Xcode/reducing-your-app-s-size",
            "Confirm Apple application thinning behavior and size-analysis guidance.",
        ),
    ],
    examples = [
        example(
            "apple-thinned-package-minimal",
            name = "Device-specific Apple size-analysis package",
            use_when = "You want an application archive thinned for one device model before uploading it for size analysis.",
        ),
    ],
)

apple_test_bundle = target_kind(
    docs = "Builds Apple test targets and can run Swift Testing tests through the generic Struo test verb.",
    impl = _apple_test_bundle_impl,
    attrs = _APPLE_XCODE_COMPILER_ATTRS + [
        attr("coverage_per_test", "bool", default = "false", docs = "Measure the complete bundle invocation as one atomic LLVM coverage unit.", configurable = False),
        attr("coverage_sources", "list<string>", default = "[]", docs = "Instrumented product source globs, separate from test registration sources.", configurable = False),
        attr("prepackage_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after linking and before resource packaging.", configurable = False),
        attr("postbuild_actions", "list<string>", default = "[]", docs = "Ordered serialized scripts run after product assembly and before final signing. Undeclared side effects require cache bypass.", configurable = False),
        attr("platform", "string", required = True, docs = "Apple platform for the tests", configurable = False),
        attr("minimum_os", "string", docs = "Minimum supported OS version"),
        attr("target_sdk_version", "string", docs = "Build-time SDK version baked into the triple. Defaults to `minimum_os`"),
        attr("sdk_variant", "string", default = "\"simulator\"", docs = "`simulator` or `device` SDK selection. Ignored on macOS", configurable = False),
        attr("xcode_developer_dir", "string", docs = "Pin a specific Xcode by overriding `DEVELOPER_DIR`. Folded into the action cache key"),
        attr("product_name", "string", docs = "Test bundle product name. Defaults to the target name", configurable = False),
        attr("bundle_id", "string", docs = "Test bundle identifier. Defaults to `dev.struo.tests.<product_name>`", configurable = False),
        attr("test_host", "target", docs = "Application target hosting the test bundle"),
        attr("_xcode_test_host", "string", docs = "Resolver-owned reference to the application designated by Xcode as the test host.", configurable = False),
        attr("_xcode_test_framework_embeds", "list<string>", docs = "Resolver-owned target references explicitly copied into the unit test bundle's Frameworks directory.", configurable = False),
        attr("resources", "list<string>", default = "[]", docs = "Resource glob patterns bundled into the test bundle"),
        attr("_literal_resources", "bool", docs = "Resolver-owned marker that resource entries are literal paths, not globs", configurable = False),
        attr("structured_resources", "list<string>", default = "[]", docs = "Resource directory roots whose own basename is preserved inside the test bundle"),
        attr("asset_catalogs", "list<string>", default = "[]", docs = "Asset catalog paths compiled into the test bundle"),
        attr("info_plist", "string", docs = "Info.plist template path"),
        attr("info_plist_substitutions", "map<string,string>", default = "{}", docs = "Build-setting values substituted into `$(NAME)` or `${NAME}` placeholders in the Info.plist template", configurable = False),
        attr("entitlements", "string", docs = "Entitlements plist path"),
        attr("destination", "string", docs = "Simulator, device, or local destination selector"),
        attr("device_type", "string", docs = "Simulator device type to run on, as listed by `xcrun simctl list devicetypes`, such as `iPad Air 11-inch (M2)`. Defaults to iPhone 15, Apple Watch Series 9 (45mm), Apple TV 4K (3rd generation), or Apple Vision Pro for the platform"),
        attr("os_version", "string", docs = "Simulator runtime version to run on, as listed by `xcrun simctl list runtimes`, such as `18.2`. Defaults to the runtime matching the SDK the target was built with"),
        attr("test_plan", "string", docs = "XCTest plan path"),
        attr("test_env", "map<string,string>", default = "{}", docs = "Environment variables passed to the test runner"),
        attr("test_arguments", "list<string>", default = "[]", docs = "Arguments passed to the test process", configurable = False),
        attr("skipped_tests", "list<string>", default = "[]", docs = "Suite or case identifiers excluded from the test run", configurable = False),
        attr("sdk_frameworks", "list<string>", default = "[]", docs = "Apple software development kit frameworks linked by name"),
        attr("weak_sdk_frameworks", "list<string>", default = "[]", docs = "Apple software development kit frameworks linked weakly"),
        attr("sdk_dylibs", "list<string>", default = "[]", docs = "Apple software development kit dynamic libraries linked by name"),
        attr("linkopts", "list<string>", default = "[]", docs = "Extra linker flags"),
        attr("swift_flags", "list<string>", default = "[]", docs = "Extra Swift compiler flags"),
        attr("explicit_modules", "bool", default = "false", docs = "Discover and cache compiler module dependencies as individual build actions."),
        attr("dependency_check", "string", default = "off", docs = "Use error to reject undeclared imports during explicit module builds; off preserves native compatibility.", configurable = False, allowed_values = ["off", "error"]),
        attr("_declared_deps", "list<string>", docs = "Resolver-owned dependency declarations before import inference.", configurable = False),
        attr("_xcode_inferred_xcframeworks", "list<string>", docs = "Resolver-owned XCFramework modules discovered through imports rather than linked by the target.", configurable = False),
        attr("binary_swift_plugins", "list<string>", default = "[]", docs = "Prebuilt Swift macro executables in `<executable>#<module>` form", configurable = False),
        attr("clang_flags", "list<string>", default = "[]", docs = "Extra Clang compiler flags applied to C, C++, Objective-C, and Objective-C++ test sources"),
        attr("_xcode_clang_warning_flags", "map<string,string>", default = "{}", docs = "Resolver-owned Xcode warning flags, encoded as JSON lists keyed by Clang language", configurable = False),
        attr("per_source_clang_flags", "map<string,string>", default = "{}", docs = "JSON-encoded Clang compiler flag lists keyed by test source path"),
        attr("per_source_language", "map<string,string>", default = "{}", docs = "Clang language (`c`, `objective-c`, `c++` or `objective-c++`) keyed by source path, overriding the language its extension implies"),
        attr("defines", "list<string>", default = "[]", docs = "Conditional compilation definitions shared by Swift and Clang for compatibility"),
        attr("swift_defines", "list<string>", default = "[]", docs = "Swift conditional compilation conditions"),
        attr("clang_defines", "list<string>", default = "[]", docs = "C-family preprocessor definitions"),
        attr("exported_header_dirs", "list<string>", default = "[]", docs = "Header search directories exported by the test target"),
        attr("private_header_dirs", "list<string>", default = "[]", docs = "Private header search directories used while compiling tests"),
        attr("_xcode_header_input_dirs", "list<string>", docs = "Resolver-owned directories scanned for header inputs without adding compiler search paths.", configurable = False),
        attr("private_headers", "list<string>", default = "[]", docs = "Private header files required while compiling tests"),
        attr("project_quote_headers", "list<string>", default = "[]", docs = "Workspace-relative project headers available by basename to quoted includes", configurable = False),
        attr("project_quote_headers_clang_only", "bool", default = "false", docs = "Omit the project header map from the Swift compiler", configurable = False),
        attr("bridging_header", "string", docs = "Objective-C bridging header imported into Swift test sources"),
        attr("prefix_header", "string", docs = "Prefix header included before every C-family test source"),
        attr("prebuild_actions", "list<string>", default = "[]", docs = "Ordered serialized build preparation actions that run before compilation.", configurable = False),
        attr("swift_testing", "bool", default = "false", docs = "Run sources that use Swift Testing (`import Testing`) through the generic Struo test verb"),
        attr("_xcode_generated_test_imports", "bool", docs = "Resolver-owned support for either test framework in script-generated Swift.", configurable = False),
        attr("ui_testing", "bool", default = "false", docs = "Package the test bundle in the platform test runner and launch an application under test", configurable = False),
        attr("labels", "list<string>", default = "[]", docs = "Agent-readable labels used for filtering or policy"),
    ],
    deps = [
        dep("deps", ["apple_linkable", "apple_application", "apple_swift_plugin", "native_linkable", "apple_generated_files"], "Code under test, optional host application, native linkables, Swift compiler plugins, and generated package files"),
        dep("build_order", ["apple_test_bundle"], "Test bundles built first without linking, embedding, or running their tests"),
        dep("build_tools", ["apple_executable"], "Host executables used at build time, not linked into the product"),
        _APPLE_XCODE_MODULEMAP_PRODUCTS,
        _ARTIFACT_TOOL_ROLE,
        dep("test_tools", ["apple_application", "apple_executable"], "Runtime command-line tools staged beside the test bundle, without linking or selecting a test host"),
    ],
    providers = ["apple_test_bundle", "apple_bundle", "struo_test_info"],
    verbs = [
        verb("build", ["default", "bundle", "dsyms"]),
        verb("test", ["default", "test_results", "coverage"]),
        verb("test-discovery", ["test_inventory"]),
    ],
    examples = [
        example(
            "apple-test-bundle-minimal",
            name = "Minimal Swift Testing bundle",
            use_when = "You want a modern Swift Testing target without a host application.",
        ),
    ],
)


swift_package_plugin = target_kind(
    docs = "Compiles one Swift package build-tool plugin against the selected toolchain's plugin library, once for every target that applies it, and names the host tools its commands run.",
    impl = _apple_package_plugin_impl,
    attrs = _DEPENDENCY_INVENTORY_ATTRS + [
        attr("package_path", "string", required = True, docs = "Workspace-relative path of the package declaring the plugin.", configurable = False),
        attr("plugin_name", "string", required = True, docs = "Plugin target to compile.", configurable = False),
        attr("tools_version", "string", default = "5.9.0", docs = "Swift tools version of the declaring package, which selects the plugin API and language version.", configurable = False),
        attr("tools", "string", default = "[]", docs = "Resolver-owned JSON list of the tools the plugin's commands run: a name with the dependencies that may build it, or the path of an executable artifact bundle.", configurable = False),
        attr("xcode_developer_dir", "string", docs = "Xcode Developer directory used to select the host Swift toolchain.", configurable = False),
    ],
    deps = [
        dep("deps", ["apple_application", "apple_executable", "artifact"], "Host tools the plugin's commands run and extracted artifact bundles"),
    ],
    providers = ["swift_package_plugin"],
    verbs = [verb("build", ["default"])],
    source_references = [
        source_reference("swift-package-manager", "DefaultPluginScriptRunner", "https://github.com/swiftlang/swift-package-manager/blob/main/Sources/SPMBuildCore/Plugins/DefaultPluginScriptRunner.swift", "Compiles a plugin against the plugin library and exchanges framed messages with it."),
    ],
    examples = [example("swift-package-build-tools", name = "Swift package source generator", use_when = "A package target uses a build-tool plugin to generate Swift sources.", platforms = ["macos"], entrypoint = "swift_package_workspace")],
)

swift_package_build_tools = target_kind(
    docs = "Runs Swift package build-tool plugins on a target that applies them, runs the commands they declare, and provides generated sources, headers, and resources to native Apple targets.",
    impl = _apple_build_tools_impl,
    attrs = [
        attr("package_path", "string", required = True, docs = "Workspace-relative path of the package declaring the target. Absolute paths are accepted for compatibility.", configurable = False),
        attr("target_name", "string", required = True, docs = "Native package target whose build-tool plugins run.", configurable = False),
        attr("plugin_plan", "string", docs = "Resolver-owned JSON plan for the target: its plugins in order and the package graph they are told about. Without it the Swift toolchain plans the plugins.", configurable = False),
        attr("build_role", "string", default = "destination", docs = "Plugin output role, tools for host consumers or destination for application consumers.", configurable = False, allowed_values = ["tools", "destination"]),
        attr("dependencies", "map<string,string>", default = "{}", docs = "Resolver-owned JSON dependency records keyed by package identity, containing path, authoritative pin, and manifest locations for isolated planning.", configurable = False),
        attr("per_language_clang_flags", "map<string,string>", default = "{}", docs = "Resolver-owned JSON flag arrays keyed by c or cxx, applied to generated native sources.", configurable = False),
        attr("traits", "list<string>", default = "[]", docs = "Enabled package traits.", configurable = False),
        attr("declares_traits", "bool", default = "false", docs = "Whether the consuming package declares traits, including when its resolved selection is empty.", configurable = False),
        attr("platform", "string", default = "macos", docs = "Destination platform used when planning the consuming target.", configurable = False),
        attr("minimum_os", "string", default = "13.0", docs = "Minimum destination operating system version.", configurable = False),
        attr("sdk_variant", "string", default = "simulator", docs = "Destination SDK variant, simulator or device.", configurable = False),
        attr("configuration", "string", default = "Debug", docs = "Package configuration; names containing debug or development select debug, other names select release.", configurable = False),
        attr("xcode_developer_dir", "string", docs = "Xcode Developer directory used to select the host Swift toolchain.", configurable = False),
    ],
    deps = [
        dep("deps", ["swift_package_plugin"], "Compiled build-tool plugins the target applies"),
    ],
    providers = ["apple_generated_files"],
    verbs = [verb("build", ["default"])],
    source_references = [
        source_reference("swift-build", "CustomTaskProducer", "https://github.com/swiftlang/swift-build/blob/main/Sources/SWBTaskConstruction/TaskProducers/OtherTaskProducers/CustomTaskProducer.swift", "Models build-tool commands with explicit inputs, outputs, environment, and working directory."),
    ],
    examples = [example("swift-package-build-tools", name = "Swift package source generator", use_when = "A package target uses a build-tool plugin to generate Swift sources.", platforms = ["macos"], entrypoint = "swift_package_workspace")],
)
