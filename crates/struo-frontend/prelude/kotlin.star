def _kotlin_apple_sources(ctx):
    return _filter_by_extensions(glob(ctx["srcs"]), [".kt", ".kts"])

def _kotlin_apple_attr(attrs, key, default):
    value = attrs.get(key)
    if value == None:
        return default
    return value

def _kotlin_apple_default_target(platform, sdk_variant, arch):
    if platform == "ios":
        if sdk_variant == "device":
            if arch == "arm64":
                return "ios_arm64"
        elif arch == "arm64":
            return "ios_simulator_arm64"
        elif arch == "x86_64":
            return "ios_x64"
    if platform == "macos" or platform == "macosx":
        if arch == "arm64":
            return "macos_arm64"
        if arch == "x86_64":
            return "macos_x64"
    if platform == "tvos":
        if sdk_variant == "device" and arch == "arm64":
            return "tvos_arm64"
        if sdk_variant != "device" and arch == "arm64":
            return "tvos_simulator_arm64"
        if sdk_variant != "device" and arch == "x86_64":
            return "tvos_x64"
    if platform == "watchos":
        if sdk_variant == "device" and arch == "arm64":
            return "watchos_arm64"
        if sdk_variant != "device" and arch == "arm64":
            return "watchos_simulator_arm64"
        if sdk_variant != "device" and arch == "x86_64":
            return "watchos_x64"
    fail("unsupported Kotlin/Native Apple target for platform `" + platform + "`, sdk_variant `" + sdk_variant + "`, arch `" + arch + "`")

def _kotlin_apple_tool(ctx, attrs):
    configured = _kotlin_apple_attr(attrs, "kotlinc_native", "")
    if configured:
        tool = configured
    else:
        kotlin_home = _kotlin_apple_attr(attrs, "kotlin_home", "")
        if kotlin_home:
            tool = kotlin_home + "/bin/kotlinc-native"
        else:
            tool = host_which("kotlinc-native")
    version = host_command([tool, "-version"]).strip()
    identity = "struo.kotlin.apple.native.v1\x00" + tool + "\x00" + version
    return (tool, identity)

def _kotlin_apple_trim_framework_suffix(path):
    suffix = ".framework"
    if _ends_with(path, suffix):
        return path[:len(path) - len(suffix)]
    return path

def _kotlin_apple_java_env(attrs):
    env = {}
    java_home = _kotlin_apple_attr(attrs, "java_home", "") or host_env("JAVA_HOME")
    if java_home:
        env["JAVA_HOME"] = java_home
        env["PATH"] = java_home + "/bin:/usr/bin:/bin:/usr/sbin:/sbin"
    return env

def _kotlin_apple_framework_impl(ctx):
    attrs = _configured_attrs(ctx)
    platform = _kotlin_apple_attr(attrs, "platform", "")
    if not platform:
        fail(ctx["label"]["id"] + ": `platform` is required")
    sdk_variant = _kotlin_apple_attr(attrs, "sdk_variant", "simulator")
    arch = _kotlin_apple_attr(attrs, "arch", "") or host_arch()
    target = _kotlin_apple_attr(attrs, "target", "") or _kotlin_apple_default_target(platform, sdk_variant, arch)
    product_name = _kotlin_apple_attr(attrs, "product_name", "") or ctx["label"]["name"]
    module_name = _kotlin_apple_attr(attrs, "module_name", "") or product_name
    compiler_opts = _kotlin_apple_attr(attrs, "compiler_opts", [])
    konan_data_dir = _kotlin_apple_attr(attrs, "konan_data_dir", "")

    sources = _kotlin_apple_sources(ctx)
    if len(sources) == 0:
        fail("kotlin_apple_framework " + ctx["label"]["id"] + " has no Kotlin sources (.kt/.kts)")

    tool, identity = _kotlin_apple_tool(ctx, attrs)
    framework_dir = product_name + ".framework"
    framework_path = ctx["build_dir"] + "/" + framework_dir
    framework_binary = declare_output(framework_dir + "/" + product_name)
    framework_header = declare_output(framework_dir + "/Headers/" + product_name + ".h")
    framework_modulemap = declare_output(framework_dir + "/Modules/module.modulemap")
    framework_info_plist = declare_output(framework_dir + "/Info.plist")
    framework_files = [
        framework_binary,
        framework_header,
        framework_modulemap,
        framework_info_plist,
    ]
    output_base = _kotlin_apple_trim_framework_suffix(framework_path)
    compile_env = _kotlin_apple_java_env(attrs)
    if konan_data_dir:
        compile_env["KONAN_DATA_DIR"] = konan_data_dir
    argv = [
        tool,
        "-target", target,
        "-produce", "framework",
        "-module-name", module_name,
        "-o", output_base,
    ] + compiler_opts + sources

    prepare_path(framework_path, kind = "remove", identifier = "kotlin_apple_framework_clean:" + ctx["label"]["id"])

    run_action(
        display_name = "Compile Kotlin native framework · " + ctx["label"]["name"],
        history = _action_history(ctx, "kotlin", "native.compile", [target]),
        presentation = _action_metadata(platforms = [_action_platform("kotlin-native", target)]),
        source_files = _action_source_files(sources),
        argv = argv,
        inputs = sources,
        outputs = framework_files,
        env = compile_env,
        toolchain_identity = identity + "\x00target\x00" + target + "\x00module\x00" + module_name + "\x00konan_data_dir\x00" + konan_data_dir,
        identifier = "kotlin_apple_framework:" + ctx["label"]["id"],
    )

    framework_bundle = {
        "path": framework_path,
        "module_name": module_name,
        "files": framework_files,
        "binary": framework_binary,
        "label_id": ctx["label"]["id"],
    }

    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "kotlin_apple_framework",
        "platform": platform,
        "sdk_variant": sdk_variant,
        "arch": arch,
        "target": target,
        "framework_path": ctx["build_dir"] + "/" + framework_dir,
        "framework_module_name": module_name,
        "framework_files": framework_files,
        "transitive_link_framework_bundles": [framework_bundle],
        "transitive_framework_bundles": [framework_bundle],
        "transitive_frameworks": [framework_path],
        "affected_inputs": sources,
    }

kotlin_apple_framework = target_kind(
    docs = "Compiles Kotlin/Native sources into an Apple framework bundle that Apple app and test targets can import and embed.",
    attrs = [
        attr("platform", "string", required = True, docs = "Apple platform such as `ios`, `macos`, `tvos`, or `watchos`.", configurable = False),
        attr("sdk_variant", "string", default = "\"simulator\"", docs = "`simulator` or `device`; ignored for macOS target inference.", configurable = False),
        attr("arch", "string", docs = "Target architecture used for Kotlin/Native target inference. Defaults to the host arch.", configurable = False),
        attr("target", "string", docs = "Kotlin/Native target, such as `ios_arm64`, `ios_simulator_arm64`, or `macos_arm64`. Defaults from platform, sdk_variant, and arch.", configurable = False),
        attr("product_name", "string", docs = "Framework product name. Defaults to the target name.", configurable = False),
        attr("module_name", "string", docs = "Swift/ObjC module name exported by the framework. Defaults to product_name.", configurable = False),
        attr("kotlinc_native", "string", docs = "Override kotlinc-native path.", configurable = False),
        attr("kotlin_home", "string", docs = "Kotlin/Native installation root used to find bin/kotlinc-native.", configurable = False),
        attr("java_home", "string", docs = "Java runtime home exposed to kotlinc-native. Defaults to JAVA_HOME when available.", configurable = False),
        attr("konan_data_dir", "string", docs = "Optional Kotlin/Native cache directory exposed as KONAN_DATA_DIR.", configurable = False),
        attr("compiler_opts", "list<string>", default = "[]", docs = "Additional kotlinc-native arguments appended after Struo-managed flags.", configurable = False),
    ],
    deps = [],
    providers = ["kotlin_native_framework", "apple_framework", "apple_bundle", "native_linkable"],
    verbs = [verb("build", ["default", "framework"])],
    examples = [
        example(
            "kotlin-apple-framework-minimal",
            name = "Minimal Kotlin Apple framework",
            use_when = "Use this when shared Kotlin code should be imported from Swift or Objective-C on Apple platforms.",
        ),
        example(
            "native-mobile-shared-code-e2e",
            name = "Shared mobile code app graph",
            use_when = "Use this when an Android app should package Swift and Rust native libraries alongside an Apple app that embeds Kotlin and links Rust.",
        ),
    ],
    impl = _kotlin_apple_framework_impl,
)

def _kotlin_jvm_attr(ctx, key, default):
    return _configured_attr(ctx, key, default)

def _kotlin_jvm_dependency_role(ctx, name):
    return (ctx.get("deps_by_role") or {}).get(name) or []

# The Kotlin sources and the kotlinc flags that compile each source set as its
# own fragment.
def _kotlin_jvm_sources(ctx):
    return _kotlin_source_set_fragments(
        ctx["label"]["id"],
        _kotlin_jvm_attr(ctx, "source_sets", {}),
        _kotlin_jvm_attr(ctx, "source_set_depends_on", {}),
        _filter_by_extensions(glob(ctx["srcs"]), [".kt", ".kts"]),
        "jvm",
        [".kt", ".kts"],
    )

def _kotlin_jvm_java_sources(ctx):
    return _filter_by_extensions(glob(ctx["srcs"]), [".java"])

def _kotlin_jvm_compile_deps(ctx):
    return (
        ctx["deps"] +
        _kotlin_jvm_dependency_role(ctx, "associates") +
        _kotlin_jvm_dependency_role(ctx, "exported_deps") +
        _kotlin_jvm_dependency_role(ctx, "provided_deps") +
        _kotlin_jvm_dependency_role(ctx, "java_module_deps")
    )

def _kotlin_jvm_runtime_deps(ctx):
    return (
        ctx["deps"] +
        _kotlin_jvm_dependency_role(ctx, "associates") +
        _kotlin_jvm_dependency_role(ctx, "exported_deps") +
        _kotlin_jvm_dependency_role(ctx, "runtime_deps")
    )

def _kotlin_jvm_compile_jars(deps):
    jars = []
    for dep in deps:
        jars.extend(dep.get("transitive_compile_jars") or [])
        jar = dep.get("compile_jar") or dep.get("classes_jar")
        if jar:
            jars.append(jar)
    return _unique(jars)

def _kotlin_jvm_runtime_jars(deps):
    jars = []
    for dep in deps:
        jars.extend(dep.get("transitive_runtime_jars") or [])
        jar = dep.get("runtime_jar") or dep.get("compile_jar") or dep.get("classes_jar")
        if jar:
            jars.append(jar)
    return _unique(jars)

def _kotlin_jvm_classpath_separator():
    if host_os() == "windows":
        return ";"
    return ":"

def _kotlin_jvm_is_absolute(path):
    return path.startswith("/") or (len(path) > 2 and path[1] == ":")

def _kotlin_jvm_workspace_inputs(paths):
    return [path for path in paths if path and not _kotlin_jvm_is_absolute(path)]

def _kotlin_jvm_home(ctx, kotlinc):
    configured = _kotlin_jvm_attr(ctx, "kotlin_home", "")
    if configured:
        return configured
    return _parent_dir(_parent_dir(kotlinc))

def _kotlin_jvm_host_tool(ctx, name):
    override = _kotlin_jvm_attr(ctx, name, "")
    path = override or host_which(name)
    resolved = _version_manager_tool(name, path)
    if resolved:
        return resolved
    if not override and name in ["java", "javac"]:
        java_home = _kotlin_jvm_java_home(ctx)
        if java_home and host_file_exists(java_home + "/bin/" + name):
            return java_home + "/bin/" + name
    return path

def _kotlin_jvm_version(ctx, tool, kotlin_home = None):
    env = _kotlin_jvm_env(ctx)
    custom = any([_kotlin_jvm_attr(ctx, name, "") for name in ["kotlinc", "kotlin_home", "java", "javac", "java_home"]])
    opaque = any([host_env(name) for name in ["JAVACMD", "KOTLIN_COMPILER", "KOTLIN_TOOL", "KOTLIN_RUNNER", "JAVA_OPTS", "JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS", "LD_PRELOAD", "LD_LIBRARY_PATH", "DYLD_INSERT_LIBRARIES", "DYLD_LIBRARY_PATH"]])
    if custom or opaque or not _kotlin_jvm_is_absolute(tool):
        return host_command([tool, "-version"], env = env, merge_stderr = True).strip()
    java = (env["JAVA_HOME"] + "/bin/java" if env.get("JAVA_HOME") else _kotlin_jvm_host_tool(ctx, "java")) if kotlin_home else tool
    jdk = _parent_dir(_parent_dir(java)) if java else ""
    if not _kotlin_jvm_is_absolute(jdk) or not host_file_exists(jdk + "/lib/modules") or not host_file_exists(jdk + "/release"):
        return host_command([tool, "-version"], env = env, merge_stderr = True).strip()
    inputs = [jdk + "/bin", jdk + "/lib", jdk + "/release"]
    if host_path_exists(jdk + "/conf"):
        inputs.append(jdk + "/conf")
    if kotlin_home:
        if not _kotlin_jvm_is_absolute(kotlin_home) or not host_file_exists(kotlin_home + "/lib/kotlin-compiler.jar"):
            return host_command([tool, "-version"], env = env, merge_stderr = True).strip()
        inputs.extend([kotlin_home + "/bin", kotlin_home + "/lib"])
    return host_cached_command([tool, "-version"], inputs = inputs, env = env, merge_stderr = True).strip()

def _kotlin_jvm_tools(ctx, include_java, include_javac = False, include_kotlinc = True):
    kotlinc = _kotlin_jvm_host_tool(ctx, "kotlinc")
    kotlin_home = _kotlin_jvm_home(ctx, kotlinc)
    stdlib = _kotlin_jvm_attr(ctx, "kotlin_stdlib", "") or kotlin_home + "/lib/kotlin-stdlib.jar"
    if not host_file_exists(stdlib):
        fail(ctx["label"]["id"] + ": Kotlin standard library not found at `" + stdlib + "`; set `kotlin_stdlib` or `kotlin_home`")
    env = _kotlin_jvm_env(ctx)
    java_home = env.get("JAVA_HOME")
    launcher = java_home + "/bin/java" if java_home else ""
    if launcher and not host_file_exists(launcher):
        launcher = ""
    version = None
    identity = "struo.kotlin.jvm.java_only.v1\x00"
    if include_kotlinc or not launcher or host_env("JAVACMD"):
        version = _kotlin_jvm_version(ctx, kotlinc, kotlin_home)
        identity = "struo.kotlin.jvm.v1\x00" + kotlinc + "\x00" + version + "\x00"
    tools = {
        "kotlinc": kotlinc,
        "version": version,
        "kotlin_home": kotlin_home,
        "kotlin_stdlib": stdlib,
        "identity": identity + host_file_sha256(stdlib),
    }
    if launcher:
        tools["identity"] += "\x00compiler_java\x00" + launcher + "\x00" + _kotlin_jvm_version(ctx, launcher)
    if include_java:
        java = _kotlin_jvm_host_tool(ctx, "java")
        tools["java"] = java
        tools["identity"] = tools["identity"] + "\x00java\x00" + java + "\x00" + _kotlin_jvm_version(ctx, java)
    if include_javac or ctx.get("verb") == "test":
        javac = _kotlin_jvm_host_tool(ctx, "javac")
        tools["javac"] = javac
        tools["identity"] = tools["identity"] + "\x00javac\x00" + javac + "\x00" + _kotlin_jvm_version(ctx, javac)
    return tools

def _kotlin_jvm_java_home(ctx):
    java_home = _kotlin_jvm_attr(ctx, "java_home", "") or host_env("JAVA_HOME")
    if java_home:
        return java_home
    path = host_which_optional("java")
    java = _version_manager_tool("java", path)
    return _parent_dir(_parent_dir(java)) if java and java != path else ""

def _kotlin_jvm_env(ctx):
    env = {}
    java_home = _kotlin_jvm_java_home(ctx)
    if java_home:
        env["JAVA_HOME"] = java_home
        env["PATH"] = java_home + "/bin:/usr/bin:/bin:/usr/sbin:/sbin"
    return env

def _kotlin_jvm_data(ctx):
    direct = glob(_kotlin_jvm_attr(ctx, "data", []))
    return _collect_transitive(_kotlin_jvm_runtime_deps(ctx), "transitive_data", direct)

def _kotlin_jvm_output_name(ctx):
    return _kotlin_jvm_attr(ctx, "output", "") or ctx["label"]["name"] + ".jar"

def _kotlin_jvm_compile_argv(ctx, tools, sources, fragment_args, compile_jars, output):
    associates = _kotlin_jvm_compile_jars(_kotlin_jvm_dependency_role(ctx, "associates"))
    plugin_jars = [_package_relative(ctx, path) for path in _kotlin_jvm_attr(ctx, "compiler_plugin_jars", [])]
    module_name = _kotlin_jvm_attr(ctx, "module_name", "") or ctx["label"]["name"]
    args = [
        tools["kotlinc"],
        "-jvm-target", _kotlin_jvm_attr(ctx, "jvm_target", "17"),
        "-module-name", module_name,
    ]
    language_version = _kotlin_jvm_attr(ctx, "language_version", "")
    if language_version:
        args.extend(["-language-version", language_version])
    api_version = _kotlin_jvm_attr(ctx, "api_version", "")
    if api_version:
        args.extend(["-api-version", api_version])
    if len(compile_jars) > 0:
        args.extend(["-classpath", _kotlin_jvm_classpath_separator().join(compile_jars)])
    if len(associates) > 0:
        args.append("-Xfriend-paths=" + ",".join(associates))
    for plugin in plugin_jars:
        args.append("-Xplugin=" + plugin)
    for option in _kotlin_jvm_attr(ctx, "compiler_plugin_options", []):
        args.extend(["-P", option])
    args.extend(fragment_args)
    args.extend(_kotlin_jvm_attr(ctx, "kotlinc_opts", []))
    args.extend(sources)
    args.extend(["-d", output])
    return args

_KOTLIN_JVM_JAVAC_LEVEL_OPTIONS = ["--release", "-source", "--source", "-target", "--target"]

def _kotlin_jvm_javac_level(ctx, javac_opts):
    for option in javac_opts:
        if option.split("=")[0] in _KOTLIN_JVM_JAVAC_LEVEL_OPTIONS:
            return []
    target = _kotlin_jvm_attr(ctx, "jvm_target", "17")
    if target.startswith("1."):
        target = target[2:]
    return ["--release", target]

def _kotlin_jvm_compile_java(ctx, tools, java_sources, kotlin_classes, compile_jars, output, identifier, step, release = None):
    javac_opts = _kotlin_jvm_attr(ctx, "javac_opts", [])
    if release and any([option.split("=")[0] in _KOTLIN_JVM_JAVAC_LEVEL_OPTIONS for option in javac_opts]):
        _diagnostic_fail("kotlin_jvm_versioned_javac_level", "javac_opts", "versioned_java_sources cannot be combined with a Java release, source, or target override in javac_opts", "Set the base release in jvm_target instead")
    kotlin_inputs = [kotlin_classes] if kotlin_classes else []
    classpath = _unique(kotlin_inputs + [tools["kotlin_stdlib"]] + compile_jars)
    path_args = ["-classpath", _kotlin_jvm_classpath_separator().join(classpath)]
    java_module_name = _kotlin_jvm_attr(ctx, "java_module_name", "")
    if release and java_module_name and any([_basename(source) == "module-info.java" for source in java_sources]):
        modules = []
        for dep in _kotlin_jvm_dependency_role(ctx, "java_module_deps"):
            jar = dep.get("compile_jar") or dep.get("classes_jar")
            own_jars = [jar] if jar else dep.get("jars") or []
            if not own_jars or any([_kotlin_jvm_is_absolute(path) or path not in compile_jars for path in own_jars]):
                _diagnostic_fail("kotlin_jvm_module_dependency_invalid", "java_module_deps", "Java module dependency `" + (dep.get("label_id") or "unknown target") + "` must publish its own tracked compile JARs", "Select a direct library or Maven artifact, or snapshot prebuilt JARs with java_import")
            modules.extend(own_jars)
        modules = _unique(modules + [tools["kotlin_stdlib"]])
        separator = _kotlin_jvm_classpath_separator()
        if any([separator in path for path in classpath + modules]):
            _diagnostic_fail("kotlin_jvm_module_path_invalid", "java_module_deps", "Java module compilation paths must not contain the platform path separator " + repr(separator), "Rename the archive or target so its path can be passed to javac as one entry")
        path_args = [
            "-classpath", separator.join([path for path in classpath if path not in modules]),
            "--module-path", separator.join(modules),
            "--patch-module", java_module_name + "=" + kotlin_classes,
        ]
    workspace_jars = _kotlin_jvm_workspace_inputs(compile_jars)
    run_action(
        display_name = "Compile Java classes · " + ctx["label"]["name"],
        history = _action_history(ctx, "kotlin", step, [str(release)] if release else []),
        source_files = _action_source_files(_unique(java_sources + workspace_jars)),
        argv = [tools["javac"], "-encoding", "UTF-8"] + (["--release", str(release)] if release else _kotlin_jvm_javac_level(ctx, javac_opts)) + path_args + ["-d", output] + javac_opts + java_sources,
        inputs = _unique(java_sources + kotlin_inputs + workspace_jars),
        outputs = [output],
        clean_paths = [output],
        create_dirs = [output],
        env = _kotlin_jvm_env(ctx),
        toolchain_identity = tools["identity"] + "\x00kotlin_jvm_javac.v1",
        identifier = identifier + ":" + ctx["label"]["id"],
    )

def _kotlin_jvm_merge_classes(ctx, kotlin_classes, java_classes, output, identifier):
    copy_path(
        [kotlin_classes, java_classes],
        output,
        kind = "tree",
        identifier = identifier + ":" + ctx["label"]["id"],
        display_name = "Merge Kotlin and Java classes · " + ctx["label"]["name"],
        source_files = _action_source_files([kotlin_classes, java_classes]),
    )

def _kotlin_jvm_literal_glob(path):
    return "".join(["[" + ch + "]" if ch in "[*?" else ch for ch in path.elems()])

def _kotlin_jvm_incremental_supported(ctx, sources, fragments, java_sources):
    if not local_execution_state_enabled() or host_os() != "linux":
        return False
    if ctx.get("verb") not in [None, "build", "metadata"]:
        return False
    if java_sources or fragments or any([not source.endswith(".kt") for source in sources]):
        return False
    if any(["\n" in source or "\r" in source for source in sources]):
        return False
    for name in ["JAVA_TOOL_OPTIONS", "JDK_JAVA_OPTIONS", "_JAVA_OPTIONS", "JAVA_OPTS", "KOTLIN_OPTS"]:
        if host_env(name):
            return False
    for key in ["kotlinc", "kotlin_home", "kotlin_stdlib", "kotlinc_opts", "compiler_plugin_jars", "compiler_plugin_options", "source_sets", "source_set_depends_on", "manifest", "language_version", "api_version"]:
        if _kotlin_jvm_attr(ctx, key, None):
            return False
    if _kotlin_jvm_dependency_role(ctx, "associates"):
        return False
    return _kotlin_jvm_attr(ctx, "jvm_target", "17") in ["1.8", "11", "17"]

_KOTLIN_JVM_BTA_ARTIFACTS = [
    ("org/jetbrains/kotlin", "kotlin-build-tools-api", "2.4.21", "c5cd6a49bd072b529ae10809111c16a7aa0f92147e95d288354017fd65799461"),
    ("org/jetbrains/kotlin", "kotlin-build-tools-impl", "2.4.21", "3152b3e1fbaa4d48f3681734a2c0efc438359a48c8a3c5cac00d874670de1377"),
    ("org/jetbrains/kotlin", "kotlin-build-tools-cri-impl", "2.4.21", "d1849f9b98033f5333905409074ca90e6a0e17258cd0eb8befa47d795e695841"),
    ("org/jetbrains/kotlin", "kotlin-tooling-core", "2.4.21", "5fc5db083803232857408ed5c25bcc307c703b04bdef6cb2c34ebf4db611a622"),
    ("org/jetbrains/kotlin", "kotlin-compiler-embeddable", "2.4.21", "ef19419c765e7ac8404465fa026ca8fc4dbb8a822de0fc79aa53c8dce29f1d02"),
    ("org/jetbrains/kotlin", "kotlin-compiler-runner", "2.4.21", "75cd5956405697559e6925ebc5808449a2e12002d4f017275281ad3d4c0c7985"),
    ("org/jetbrains/kotlin", "kotlin-daemon-client", "2.4.21", "095903c4c4713bf91a562d226d7ba0464cf5424e76342d487deec494451ab29b"),
    ("org/jetbrains/kotlin", "kotlin-daemon-embeddable", "2.4.21", "7b3ef24674e5bcffcadfc4e43202ea314194939ecbcdd90a4770b2f1b04e0d07"),
    ("org/jetbrains/kotlin", "kotlin-stdlib", "2.4.21", "bd8250210584cb659847dce9cda660f8e9906e5def7fbebcea93dc6dcb6a88a3"),
    ("org/jetbrains/kotlin", "kotlin-script-runtime", "2.4.21", "a658cf5902a1525a06c264a5e42b437e97a6679ddeef8ca641246f270cf6a013"),
    ("org/jetbrains/kotlin", "kotlin-reflect", "1.6.10", "3277ac102ae17aad10a55abec75ff5696c8d109790396434b496e75087854203"),
    ("org/jetbrains/kotlinx", "kotlinx-coroutines-core-jvm", "1.8.0", "9860906a1937490bf5f3b06d2f0e10ef451e65b95b269f22daf68a3d1f5065c5"),
    ("org/jetbrains", "annotations", "26.0.2", "2037be378980d3ba9333e97955f3b2cde392aa124d04ca73ce2eee6657199297"),
]

def _kotlin_jvm_incremental_source():
    return """import java.io.*;
import java.nio.file.*;
import java.security.*;
import java.util.*;
import java.util.jar.*;
import java.util.stream.*;
import org.jetbrains.kotlin.buildtools.api.*;
import org.jetbrains.kotlin.buildtools.api.jvm.*;
import org.jetbrains.kotlin.buildtools.api.jvm.operations.*;

public final class StruoKotlinIncremental {
    private static final class Logger implements KotlinLogger {
        public boolean isDebugEnabled() { return true; }
        public void error(String m, Throwable t) { System.err.println(m); if (t != null) t.printStackTrace(); }
        public void warn(String m) { System.err.println(m); }
        public void warn(String m, Throwable t) { System.err.println(m); }
        public void info(String m) { System.err.println(m); }
        public void lifecycle(String m) { System.err.println(m); }
        public void debug(String m) { System.err.println(m); }
    }

    private static String archiveDigest(Path path) throws Exception {
        if (!Files.isRegularFile(path)) return null;
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        try (var input = new DigestInputStream(Files.newInputStream(path), digest)) {
            input.transferTo(OutputStream.nullOutputStream());
        }
        return HexFormat.of().formatHex(digest.digest());
    }

    public static void main(String[] args) throws Exception {
        Path state = Path.of(args[0]).toAbsolutePath();
        List<Path> support = Arrays.stream(args[1].split(java.io.File.pathSeparator))
            .map(p -> Path.of(p).toAbsolutePath()).toList();
        List<String> options = Files.readAllLines(Path.of(args[2]));
        List<Path> sources = Files.readAllLines(Path.of(args[3])).stream()
            .map(p -> Path.of(p).toAbsolutePath()).toList();
        Path classes = state.resolve("classes");
        Files.createDirectories(classes);
        KotlinToolchains tools = KotlinToolchains.loadImplementation(support);
        if (!tools.getCompilerVersion().equals("2.4.21"))
            throw new IllegalStateException("Expected Kotlin Build Tools 2.4.21");
        JvmPlatformToolchain jvm = JvmPlatformToolchain.from(tools);
        KotlinLogger logger = new Logger();
        try (KotlinToolchains.BuildSession session = tools.createBuildSession()) {
            var compile = jvm.jvmCompilationOperationBuilder(sources, classes);
            compile.getCompilerArguments().applyArgumentStrings(options);
            List<Path> snapshots = new ArrayList<>();
            var classpath = compile.getCompilerArguments().get(
                org.jetbrains.kotlin.buildtools.api.arguments.JvmCompilerArguments.CLASSPATH);
            for (int i = 0; i < classpath.size(); i++) {
                Path snapshot = state.resolve("dependency-" + i + ".bin");
                Path signature = state.resolve("dependency-" + i + ".sha256");
                String digest = archiveDigest(classpath.get(i));
                if (digest == null || !Files.isRegularFile(snapshot) || !Files.isRegularFile(signature)
                    || !digest.equals(Files.readString(signature))) {
                    Files.deleteIfExists(signature);
                    session.executeOperation(jvm.classpathSnapshottingOperationBuilder(classpath.get(i)).build())
                        .saveSnapshot(snapshot);
                    if (digest != null) Files.writeString(signature, digest);
                }
                snapshots.add(snapshot);
            }
            var ic = compile.snapshotBasedIcConfigurationBuilder(
                state.resolve("cache"), SourcesChanges.ToBeCalculated.INSTANCE, snapshots);
            ic.set(BaseIncrementalCompilationConfiguration.TRACK_CONFIGURATION_INPUTS, true);
            compile.set(JvmCompilationOperation.INCREMENTAL_COMPILATION, ic.build());
            var result = session.executeOperation(compile.build(), tools.createInProcessExecutionPolicy(), logger);
            if (result != CompilationResult.COMPILATION_SUCCESS)
                throw new IllegalStateException("Kotlin compilation failed: " + result);
        }
        Path result = state.resolve("result.jar");
        Files.deleteIfExists(result);
        try (var jar = new JarOutputStream(Files.newOutputStream(result));
             var paths = Files.walk(classes)) {
            JarEntry manifest = new JarEntry("META-INF/MANIFEST.MF");
            manifest.setTimeLocal(java.time.LocalDateTime.of(1980, 1, 1, 0, 0));
            jar.putNextEntry(manifest);
            Manifest metadata = new Manifest();
            metadata.getMainAttributes().putValue("Manifest-Version", "1.0");
            metadata.getMainAttributes().putValue("Created-By", "JetBrains Kotlin");
            if (!args[4].isEmpty()) metadata.getMainAttributes().putValue("Main-Class", args[4]);
            metadata.write(jar);
            jar.closeEntry();
            for (Path path : paths.filter(Files::isRegularFile).sorted().toList()) {
                JarEntry entry = new JarEntry(classes.relativize(path).toString().replace('\\\\', '/'));
                entry.setTimeLocal(java.time.LocalDateTime.of(1980, 1, 1, 0, 0));
                jar.putNextEntry(entry);
                Files.copy(path, jar);
                jar.closeEntry();
            }
        }
    }
}
"""

def _kotlin_jvm_incremental_compile(ctx, tools, sources, fragments, java_sources, compile_jars, output):
    if not _kotlin_jvm_incremental_supported(ctx, sources, fragments, java_sources):
        return False
    if not output.endswith(".jar"):
        return False
    output_parts = [part for part in _kotlin_jvm_output_name(ctx).split("/") if part and part != "."]
    if output_parts and output_parts[0] == "incremental":
        return False
    main_class = _kotlin_jvm_attr(ctx, "main_class", "")
    if any(["\n" in path or "\r" in path for path in compile_jars + [_kotlin_jvm_attr(ctx, "module_name", ""), main_class]]):
        return False
    java_home = _kotlin_jvm_attr(ctx, "java_home", "") or host_env("JAVA_HOME")
    java = _kotlin_jvm_attr(ctx, "java", "") or (java_home + "/bin/java" if java_home else host_which_optional("java"))
    javac = _kotlin_jvm_attr(ctx, "javac", "") or (java_home + "/bin/javac" if java_home else host_which_optional("javac"))
    if not java or not javac or not host_file_exists(java) or not host_file_exists(javac):
        return False
    tools = dict(tools)
    tools["java"] = java
    tools["javac"] = javac
    version = tools.get("version") or _kotlin_jvm_version(ctx, tools["kotlinc"], _kotlin_jvm_home(ctx, tools["kotlinc"]))
    if "kotlinc-jvm 2.4.21 " not in version:
        return False
    java_version = _kotlin_jvm_version(ctx, tools["java"])
    if 'version "17.' not in java_version or not _kotlin_jvm_version(ctx, tools["javac"]).startswith("javac 17."):
        return False
    jdk = _parent_dir(_parent_dir(tools["java"]))
    if not host_file_exists(jdk + "/lib/modules"):
        return False
    kotlin_home = _kotlin_jvm_home(ctx, tools["kotlinc"])
    implicit_jars = [kotlin_home + "/lib/kotlin-script-runtime.jar", kotlin_home + "/lib/kotlin-reflect.jar"]
    if any([not host_file_exists(path) for path in implicit_jars]):
        return False
    jdk_identity = [tools["java"], java_version, host_file_sha256(tools["java"]), host_file_sha256(tools["javac"]), host_file_sha256(jdk + "/lib/modules"), host_file_sha256(jdk + "/release")]
    support = []
    for group, artifact, version, digest in _KOTLIN_JVM_BTA_ARTIFACTS:
        destination = declare_output("incremental/support/" + artifact + ".jar")
        download_file(
            "https://repo.maven.apache.org/maven2/" + group + "/" + artifact + "/" + version + "/" + artifact + "-" + version + ".jar",
            digest,
            destination,
            identifier = "kotlin_jvm_bta:" + artifact + ":" + ctx["label"]["id"],
        )
        support.append(destination)
    source = declare_output("incremental/StruoKotlinIncremental.java")
    helper_classes = [
        declare_output("incremental/StruoKotlinIncremental.class"),
        declare_output("incremental/StruoKotlinIncremental$Logger.class"),
    ]
    helper_dir = _parent_dir(helper_classes[0])
    adapter = _kotlin_jvm_incremental_source()
    write_path(source, adapter)
    run_action(
        argv = [tools["javac"], "--release", "17", "-proc:none", "-encoding", "UTF-8", "-cp", ":".join(support), "-d", helper_dir, source],
        inputs = [source] + support,
        outputs = helper_classes,
        clean_paths = helper_classes,
        create_dirs = [helper_dir],
        env = _kotlin_jvm_env(ctx),
        toolchain_identity = tools["identity"] + "\x00" + _json_encode(jdk_identity),
        identifier = "kotlin_jvm_bta_adapter:" + ctx["label"]["id"],
    )
    helper_jar = declare_output("incremental/helper.jar")
    write_archive(
        [_artifact_entry(path, _basename(path)) for path in helper_classes],
        helper_jar,
        format = "zip",
        identifier = "kotlin_jvm_bta_adapter_jar:" + ctx["label"]["id"],
    )
    dependencies = _unique(compile_jars + [tools["kotlin_stdlib"]] + implicit_jars)
    argv = _kotlin_jvm_compile_argv(ctx, tools, [], [], dependencies, output)
    options = argv[1:len(argv) - 2] + ["-no-stdlib", "-no-reflect", "-Xdisable-default-scripting-plugin"]
    external_dependencies = [[path, host_file_sha256(path)] for path in dependencies if _kotlin_jvm_is_absolute(path)]
    options_path = declare_output("incremental/options.txt")
    sources_path = declare_output("incremental/sources.txt")
    write_path(options_path, "\n".join(options) + "\n")
    write_path(sources_path, "\n".join(sources) + "\n")
    env = _kotlin_jvm_env(ctx)
    state = local_execution_state(
        namespace = "kotlin.jvm.bta.v1",
        key = [ctx["label"]["id"], "compile"],
        compatibility = {"tools": tools["identity"], "jdk": jdk_identity, "adapter": adapter, "support": _KOTLIN_JVM_BTA_ARTIFACTS, "support_layout": "jars.v1", "options": options, "main_class": main_class, "env": env, "configuration": ctx.get("configuration"), "external_dependencies": external_dependencies},
        compatibility_inputs = _kotlin_jvm_workspace_inputs(dependencies),
        estimated_growth_bytes = 256 * 1024 * 1024,
        outputs = {output: "result.jar"},
    )
    run_action(
        display_name = "Compile Kotlin JVM classes · " + ctx["label"]["name"],
        history = _action_history(ctx, "kotlin", "jvm.compile"),
        presentation = _action_metadata(context = [_action_context("kotlin.jvm_target", _kotlin_jvm_attr(ctx, "jvm_target", "17"), "JVM " + _kotlin_jvm_attr(ctx, "jvm_target", "17"))]),
        source_files = _action_source_files(_unique(sources + _kotlin_jvm_workspace_inputs(dependencies))),
        argv = [tools["java"], "-Xmx512m", "-XX:TieredStopAtLevel=1", "-cp", ":".join([helper_jar] + support), "StruoKotlinIncremental", state["path"], ":".join(support), options_path, sources_path, main_class],
        inputs = _unique(sources + _kotlin_jvm_workspace_inputs(dependencies) + support + [helper_jar, options_path, sources_path]),
        outputs = [output],
        local_state = state,
        resources = {"memory_bytes": 768 * 1024 * 1024},
        env = env,
        toolchain_identity = tools["identity"] + "\x00kotlin.jvm.bta.v1\x00" + _json_encode([jdk_identity, external_dependencies]),
        identifier = "kotlin_jvm_compile:" + ctx["label"]["id"],
    )
    return True

def _kotlin_jvm_stateless_compile(ctx, tools, all_sources, fragment_args, compile_jars, plugin_jars, compile_output, output, module_name):
    run_action(
        display_name = "Compile Kotlin JVM classes · " + ctx["label"]["name"],
        history = _action_history(ctx, "kotlin", "jvm.compile"),
        presentation = _action_metadata(context = [_action_context("kotlin.jvm_target", _kotlin_jvm_attr(ctx, "jvm_target", "17"), "JVM " + _kotlin_jvm_attr(ctx, "jvm_target", "17"))]),
        source_files = _action_source_files(_unique(all_sources + _kotlin_jvm_workspace_inputs(compile_jars + plugin_jars))),
        argv = _kotlin_jvm_compile_argv(ctx, tools, all_sources, fragment_args, compile_jars, compile_output),
        inputs = _unique(all_sources + _kotlin_jvm_workspace_inputs(compile_jars + plugin_jars)),
        outputs = [compile_output],
        clean_paths = [compile_output] if compile_output != output else [],
        env = _kotlin_jvm_env(ctx),
        toolchain_identity = tools["identity"] + "\x00module\x00" + module_name,
        identifier = "kotlin_jvm_compile:" + ctx["label"]["id"],
    )

def _kotlin_jvm_compile(ctx, target_kind):
    sources, fragment_args = _kotlin_jvm_sources(ctx)
    java_sources = _kotlin_jvm_java_sources(ctx)
    if not sources and not java_sources:
        fail(target_kind + " " + ctx["label"]["id"] + " has no Kotlin or Java sources (.kt/.kts/.java)")
    versioned = _kotlin_jvm_attr(ctx, "versioned_java_sources", {})
    for key in versioned:
        if not key.isdigit() or key.startswith("0") or int(key) < 9:
            _diagnostic_fail("kotlin_jvm_invalid_java_release", "versioned_java_sources", "versioned_java_sources keys must be canonical Java release numbers of 9 or higher", "Use a decimal Java release such as 16")
    package = ctx["label"]["package"]
    manifest = _package_relative(ctx, _kotlin_jvm_attr(ctx, "manifest", ""))
    packaging_patterns = []
    resource_dirs = []
    for path in _kotlin_jvm_attr(ctx, "resource_dirs", []):
        parts = [part for part in path.split("/") if part and part != "."]
        if not parts or ".." in parts or _kotlin_jvm_is_absolute(path) or "\\" in path:
            _diagnostic_fail("kotlin_jvm_invalid_resource_dir", "resource_dirs", "resource_dirs requires package-relative subdirectories: " + path, "Use a subdirectory of the package such as src/main/resources")
        path = "/".join(parts)
        directory = package + "/" + path if package else path
        resource_dirs.append((path, directory))
        packaging_patterns.append(_kotlin_jvm_literal_glob(directory) + "/**")
    plugin_jars = [_package_relative(ctx, path) for path in _kotlin_jvm_attr(ctx, "compiler_plugin_jars", [])]
    all_sources = sources + java_sources
    if ctx["verb"] == "metadata":
        versioned_inputs = []
        for patterns in versioned.values():
            versioned_inputs.extend(_filter_by_extensions(glob(patterns), [".java"]))
            for pattern in patterns:
                if _kotlin_jvm_is_absolute(pattern):
                    continue
                parts = [_kotlin_jvm_literal_glob(part) for part in package.split("/") if part]
                for part in pattern.split("/"):
                    if part == ".." and parts:
                        parts.pop()
                    elif part and part != ".":
                        parts.append(part)
                packaging_patterns.append("/".join(parts))
        return {
            "affected_inputs": _unique(all_sources + _kotlin_jvm_workspace_inputs(plugin_jars) + ([manifest] if manifest else []) + [directory for _, directory in resource_dirs] + versioned_inputs),
            "affected_input_patterns": packaging_patterns,
        }

    # Default compiler probes use the persistent host cache; explicit overrides do not.
    include_kotlinc = bool(sources) or not _kotlin_jvm_attr(ctx, "kotlinc", "")
    tools = _kotlin_jvm_tools(ctx, False, bool(java_sources or versioned), include_kotlinc = include_kotlinc)
    compile_deps = _kotlin_jvm_compile_deps(ctx)
    runtime_deps = _kotlin_jvm_runtime_deps(ctx)
    compile_jars = _kotlin_jvm_compile_jars(compile_deps)
    runtime_jars = _kotlin_jvm_runtime_jars(runtime_deps)
    output = declare_output(_kotlin_jvm_output_name(ctx))
    jar_packaging = manifest or versioned or resource_dirs
    classes = declare_output("classes") if jar_packaging or java_sources else output
    compile_output = declare_output("kotlin_classes") if java_sources else classes
    module_name = _kotlin_jvm_attr(ctx, "module_name", "") or ctx["label"]["name"]
    if sources:
        managed = not jar_packaging and _kotlin_jvm_incremental_compile(ctx, tools, sources, fragment_args, java_sources, compile_jars, output)
        if not managed:
            _kotlin_jvm_stateless_compile(ctx, tools, all_sources, fragment_args, compile_jars, plugin_jars, compile_output, output, module_name)
    if java_sources:
        java_classes = declare_output("java_classes") if sources else classes
        _kotlin_jvm_compile_java(ctx, tools, java_sources, compile_output if sources else None, compile_jars, java_classes, "kotlin_jvm_javac", "jvm.compile_java")
        if sources:
            _kotlin_jvm_merge_classes(ctx, compile_output, java_classes, classes, "kotlin_jvm_merge_classes")
    packaging_sources = []
    if jar_packaging:
        jar = _kotlin_jvm_attr(ctx, "jar", "")
        if not jar:
            java_home = _kotlin_jvm_java_home(ctx)
            jar = java_home + "/bin/jar" if java_home else host_which("jar")
        jar_identity = jar + "\x00" + host_command([jar, "--version"]).strip()
        if versioned or resource_dirs:
            properties = host_command([jar, "-J-XshowSettings:properties", "--version"], merge_stderr = True)
            jar_identity += "\x00" + "\x00".join([line.strip() for line in properties.splitlines() if line.strip().startswith("java.vendor =")])
        archive_inputs = [classes]
        archive_argv = [jar, "--create", "--file", output, "--date=1980-01-01T00:00:02Z"]
        if manifest:
            archive_inputs.append(manifest)
            packaging_sources.append(manifest)
            archive_argv.extend(["--manifest", manifest])
        archive_argv.extend(["-C", classes, "."])
        for path, directory in resource_dirs:
            prefixes = directory.split("/")
            for i in range(1, len(prefixes) + 1):
                if host_symlink_target(workspace_root() + "/" + "/".join(prefixes[:i])):
                    _diagnostic_fail("kotlin_jvm_symlinked_resource", "resource_dirs", "resource_dirs does not support symlinks: " + directory, "Use real directories and files for JAR resources")
            links = walk_symlinks(path)
            if links:
                _diagnostic_fail("kotlin_jvm_symlinked_resource", "resource_dirs", "resource_dirs does not support symlinks: " + links[0].split("\x00")[0], "Use real directories and files for JAR resources")
            files = walk_files(path)
            if any([file.upper() == (directory + "/META-INF/MANIFEST.MF").upper() for file in files]):
                _diagnostic_fail("kotlin_jvm_resource_manifest", "resource_dirs", "resource_dirs must not contain META-INF/MANIFEST.MF", "Move the file out of the resource directory and select it with manifest")
            if any([file.upper().startswith((directory + "/META-INF/versions/").upper()) for file in files]):
                _diagnostic_fail("kotlin_jvm_resource_versions", "resource_dirs", "resource_dirs must not contain META-INF/versions entries", "Declare Java release variants with versioned_java_sources")
            packaging_sources.extend(files)
            archive_inputs.append(directory)
            archive_argv.extend(["-C", directory, "."])
        for release in sorted([int(key) for key in versioned]):
            patterns = versioned[str(release)]
            release_sources = _filter_by_extensions(glob(patterns), [".java"])
            if not release_sources:
                _diagnostic_fail("kotlin_jvm_versioned_sources_empty", "versioned_java_sources", "versioned_java_sources for Java " + str(release) + " matched no .java files", "Use a package-relative pattern that matches at least one .java file")
            version_classes = declare_output("java" + str(release) + "_classes")
            _kotlin_jvm_compile_java(ctx, tools, release_sources, classes, compile_jars, version_classes, "kotlin_jvm_javac_" + str(release), "jvm.compile_java_release", release = release)
            packaging_sources.extend(release_sources)
            archive_inputs.append(version_classes)
            archive_argv.extend(["--release", str(release), "-C", version_classes, "."])
        run_action(
            display_name = "Package Kotlin JVM archive · " + ctx["label"]["name"],
            source_files = _action_source_files(all_sources + packaging_sources),
            argv = archive_argv,
            inputs = archive_inputs,
            outputs = [output],
            env = _kotlin_jvm_env(ctx),
            toolchain_identity = tools["identity"] + "\x00jar\x00" + jar_identity,
            identifier = "kotlin_jvm_archive:" + ctx["label"]["id"],
        )
    elif java_sources:
        default_manifest = declare_output("archive/MANIFEST.MF")
        write_path(default_manifest, "Manifest-Version: 1.0\r\n\r\n")
        write_archive(
            [
                _artifact_entry(default_manifest, "META-INF/MANIFEST.MF"),
                _artifact_entry(classes, "", kind = "tree"),
            ],
            output,
            format = "zip",
            identifier = "kotlin_jvm_archive:" + ctx["label"]["id"],
            display_name = "Package Kotlin JVM archive · " + ctx["label"]["name"],
            source_files = _action_source_files(all_sources),
        )
    transitive_compile_jars = _unique([output] + compile_jars)
    transitive_runtime_jars = _unique([output, tools["kotlin_stdlib"]] + runtime_jars)
    return _with_android_runtime({
        "label_id": ctx["label"]["id"],
        "target_kind": target_kind,
        "compile_jar": output,
        "runtime_jar": output,
        "transitive_compile_jars": transitive_compile_jars,
        "transitive_runtime_jars": transitive_runtime_jars,
        "transitive_imported_jars": _collect_transitive(compile_deps + runtime_deps, "transitive_imported_jars", [tools["kotlin_stdlib"]]),
        "transitive_multi_release_jars": _collect_transitive(compile_deps + runtime_deps, "transitive_multi_release_jars", [output] if versioned else []),
        "transitive_data": _kotlin_jvm_data(ctx),
        "affected_inputs": _unique(all_sources + _kotlin_jvm_workspace_inputs(compile_jars + plugin_jars) + packaging_sources),
    }, runtime_deps)

def _kotlin_jvm_library_impl(ctx):
    return _kotlin_jvm_compile(ctx, "kotlin_jvm_library")

def _kotlin_jvm_binary_impl(ctx):
    if ctx["verb"] != "run":
        return _kotlin_jvm_compile(ctx, "kotlin_jvm_binary")
    tools = _kotlin_jvm_tools(ctx, True)
    binary_jar = ctx["build_dir"] + "/" + _kotlin_jvm_output_name(ctx)
    runtime_jars = _unique([binary_jar, tools["kotlin_stdlib"]] + _kotlin_jvm_runtime_jars(_kotlin_jvm_runtime_deps(ctx)))
    data = _kotlin_jvm_data(ctx)
    run_dir = ctx["build_dir"] + "/run"
    marker = run_dir + "/run.json"
    log = run_dir + "/stdout.log"
    env = _kotlin_jvm_env(ctx)
    for name in _kotlin_jvm_attr(ctx, "env_inherit", []):
        value = host_env(name)
        if value:
            env[name] = value
    for name, value in _kotlin_jvm_attr(ctx, "run_env", {}).items():
        env[name] = value
    prepare_path(run_dir, kind = "directory", identifier = "kotlin_jvm_run_prepare:" + ctx["label"]["id"])
    run_action(
        display_name = "Run Kotlin executable · " + ctx["label"]["name"],
        source_files = _action_source_files(_unique(_kotlin_jvm_workspace_inputs(runtime_jars) + data)),
        argv = [tools["java"]] + _kotlin_jvm_attr(ctx, "jvm_flags", []) + [
            "-cp", _kotlin_jvm_classpath_separator().join(runtime_jars),
            _kotlin_jvm_attr(ctx, "main_class", ""),
        ] + _kotlin_jvm_attr(ctx, "args", []) + ((ctx.get("run") or {}).get("args") or []),
        inputs = _unique(_kotlin_jvm_workspace_inputs(runtime_jars) + data),
        outputs = [run_dir, log],
        stdout = log,
        stderr = log,
        env = env,
        cacheable = False,
        toolchain_identity = tools["identity"] + "\x00main\x00" + _kotlin_jvm_attr(ctx, "main_class", ""),
        identifier = "kotlin_jvm_run:" + ctx["label"]["id"],
    )
    write_path(marker, _run_result_json(ctx["label"]["id"]))
    return {
        "label_id": ctx["label"]["id"],
        "target_kind": "kotlin_jvm_binary",
        "compile_jar": binary_jar,
        "runtime_jar": binary_jar,
        "transitive_runtime_jars": runtime_jars,
        "transitive_imported_jars": _collect_transitive(_kotlin_jvm_runtime_deps(ctx), "transitive_imported_jars", [tools["kotlin_stdlib"]]),
        "transitive_data": data,
    }

def _kotlin_jvm_compile_test_runner(ctx, tools):
    source = declare_output("test_runner/StruoJvmTestRunner.java")
    classes = declare_output("test_runner/classes")
    classes_hash = declare_output("test_runner/classes.sha256")
    framework = _kotlin_jvm_attr(ctx, "test_framework", "reflection")
    if framework not in ["reflection", "junit4", "junit5"]:
        fail("unsupported Kotlin JVM test_framework `" + framework + "`; use `reflection`, `junit4`, or `junit5`")
    jars = _kotlin_jvm_runtime_jars(_kotlin_jvm_runtime_deps(ctx)) if framework != "reflection" else []
    argv = [tools["javac"], "-encoding", "UTF-8", "-d", classes]
    if jars:
        argv.extend(["-classpath", _kotlin_jvm_classpath_separator().join(jars)])
    write_path(source, _jvm_test_runner_source(junit4 = framework == "junit4", junit5 = framework == "junit5"))
    run_action(
        display_name = "Compile JVM test runner · " + ctx["label"]["name"],
        source_files = _action_source_files([source]),
        argv = argv + [source],
        inputs = [source] + _kotlin_jvm_workspace_inputs(jars),
        outputs = [classes],
        clean_paths = [classes],
        create_dirs = [classes],
        env = _kotlin_jvm_env(ctx),
        toolchain_identity = tools["identity"] + "\x00kotlin_jvm_test_runner_javac.v1",
        identifier = "kotlin_jvm_test_runner_compile:" + ctx["label"]["id"],
    )
    write_tree_digest(classes, classes_hash, identifier = "kotlin_jvm_test_runner_digest:" + ctx["label"]["id"])
    return (classes, classes_hash)

def _kotlin_jvm_coverage_classfiles(ctx, tools, classes, runtime_jars):
    deps = _kotlin_jvm_runtime_deps(ctx)
    imported = _collect_transitive(deps, "transitive_imported_jars", [tools["kotlin_stdlib"]])
    classfiles = _unique([classes] + [jar for jar in runtime_jars if jar not in imported])
    _jvm_check_coverage_dependencies(ctx, deps, classfiles)
    return classfiles

def _kotlin_jvm_test_env(ctx, test_dir):
    env = _kotlin_jvm_env(ctx)
    env["HOME"] = test_dir + "/home"
    for name in _kotlin_jvm_attr(ctx, "env_inherit", []):
        value = host_env(name)
        if value:
            env[name] = value
    for name, value in _kotlin_jvm_attr(ctx, "env", {}).items():
        env[name] = value
    for name, value in _kotlin_jvm_attr(ctx, "test_env", {}).items():
        env[name] = value
    return env

def _kotlin_jvm_test_info(ctx, command_argv, command_env, results, log, native_results):
    return {
        "schema": "struo.test_info.v1",
        "target": ctx["label"]["id"],
        "runner": {
            "type": "kotlin_jvm",
            "display_name": "Kotlin Java virtual machine test",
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
        "listing": {
            "supported": True,
            "strategy": "scan_compiled_classes",
        },
        "filtering": {
            "case_filtering": "class_or_method",
        },
        "sharding": {
            "supported": False,
        },
        "retries": {
            "supported": False,
            "default_attempts": 1,
        },
        "execution": {
            "cacheable": not _kotlin_jvm_attr(ctx, "coverage_per_test", False),
            "timeout_ms": _kotlin_jvm_attr(ctx, "timeout_ms", None),
            "run_from_workspace_root": True,
        },
        "labels": _kotlin_jvm_attr(ctx, "labels", []),
        "metadata": {},
    }

def _kotlin_jvm_test_impl(ctx):
    sources, fragment_args = _kotlin_jvm_sources(ctx)
    java_sources = _kotlin_jvm_java_sources(ctx)
    if not sources and not java_sources:
        fail("kotlin_jvm_test " + ctx["label"]["id"] + " has no Kotlin or Java test sources (.kt/.kts/.java)")
    tools = _kotlin_jvm_tools(ctx, True, True)
    compile_jars = _kotlin_jvm_compile_jars(_kotlin_jvm_compile_deps(ctx))
    runtime_jars = _kotlin_jvm_runtime_jars(_kotlin_jvm_runtime_deps(ctx))
    plugin_jars = [_package_relative(ctx, path) for path in _kotlin_jvm_attr(ctx, "compiler_plugin_jars", [])]
    classes = declare_output("test/classes")
    classes_hash = declare_output("test/classes.sha256")
    all_sources = sources + java_sources
    kotlin_classes = None
    if sources:
        kotlin_classes = declare_output("test/kotlin_classes") if java_sources else classes
        run_action(
            display_name = "Compile Kotlin tests · " + ctx["label"]["name"],
            history = _action_history(ctx, "kotlin", "test.compile"),
            presentation = _action_metadata(context = [_action_context("kotlin.jvm_target", _kotlin_jvm_attr(ctx, "jvm_target", "17"), "JVM " + _kotlin_jvm_attr(ctx, "jvm_target", "17"))]),
            source_files = _action_source_files(_unique(all_sources + _kotlin_jvm_workspace_inputs(compile_jars + plugin_jars))),
            argv = _kotlin_jvm_compile_argv(ctx, tools, all_sources, fragment_args, compile_jars, kotlin_classes),
            inputs = _unique(all_sources + _kotlin_jvm_workspace_inputs(compile_jars + plugin_jars)),
            outputs = [kotlin_classes],
            clean_paths = [kotlin_classes],
            create_dirs = [kotlin_classes],
            env = _kotlin_jvm_env(ctx),
            toolchain_identity = tools["identity"] + "\x00kotlin_jvm_test_compile.v1",
            identifier = "kotlin_jvm_test_compile:" + ctx["label"]["id"],
        )
    if java_sources:
        java_classes = declare_output("test/java_classes") if sources else classes
        _kotlin_jvm_compile_java(ctx, tools, java_sources, kotlin_classes, compile_jars, java_classes, "kotlin_jvm_test_javac", "test.compile_java")
        if sources:
            _kotlin_jvm_merge_classes(ctx, kotlin_classes, java_classes, classes, "kotlin_jvm_test_merge_classes")
    write_tree_digest(classes, classes_hash, identifier = "kotlin_jvm_test_classes_digest:" + ctx["label"]["id"])
    runner_classes, runner_hash = _kotlin_jvm_compile_test_runner(ctx, tools)
    test_dir = _test_output_dir(ctx)
    results = test_dir + "/test_results.json"
    log = test_dir + "/kotlin-jvm-test.log"
    native_results = test_dir + "/native_results.txt"
    runtime_classpath = _unique([runner_classes, classes, tools["kotlin_stdlib"]] + runtime_jars)
    command_argv = [tools["java"], "-ea"] + _kotlin_jvm_attr(ctx, "jvm_flags", []) + [
        "-cp", _kotlin_jvm_classpath_separator().join(runtime_classpath),
        "StruoJvmTestRunner",
        classes,
        results,
        log,
        native_results,
        ctx["label"]["id"],
        "kotlin_jvm",
    ]
    test_class = _kotlin_jvm_attr(ctx, "test_class", "")
    if test_class:
        command_argv.append(test_class)
    command_argv.extend(_kotlin_jvm_attr(ctx, "args", []))
    command_env = _kotlin_jvm_test_env(ctx, test_dir)
    provider = {
        "label_id": ctx["label"]["id"],
        "target_kind": "kotlin_jvm_test",
        "classes_dir": classes,
        "classes_hash": classes_hash,
        "affected_inputs": _unique(all_sources + _kotlin_jvm_workspace_inputs(compile_jars + plugin_jars) + _kotlin_jvm_data(ctx)),
        "test_info": _kotlin_jvm_test_info(ctx, command_argv, command_env, results, log, native_results),
    }
    measured = _kotlin_jvm_attr(ctx, "coverage_per_test", False)
    configuration = None
    if measured:
        prefix = command_argv[:command_argv.index("StruoJvmTestRunner") + 2]
        configuration = _jvm_coverage_configuration(ctx, provider, prefix, command_env, _unique(all_sources + _kotlin_jvm_data(ctx)), _kotlin_jvm_coverage_classfiles(ctx, tools, classes, runtime_jars), "kotlin_jvm")
    discovery = ctx["verb"] == "test-discovery"
    provider["test_inventory"] = test_dir + "/inventory.json"
    if ctx["verb"] != "test" and not discovery:
        return provider
    runtime_file_inputs = []
    for entry in runtime_classpath:
        if entry != runner_classes and entry != classes:
            runtime_file_inputs.append(entry)
    if measured:
        _jvm_coverage_actions(ctx, configuration, _unique([classes_hash, runner_hash] + _kotlin_jvm_workspace_inputs(runtime_file_inputs) + _kotlin_jvm_data(ctx)), command_env)
        return provider
    if discovery:
        command_env["STRUO_TEST_INVENTORY"] = execution_path(provider["test_inventory"])
    run_action(
        display_name = "Run Kotlin tests · " + ctx["label"]["name"],
        source_files = _action_source_files(_unique([classes_hash, runner_hash] + _kotlin_jvm_workspace_inputs(runtime_file_inputs) + _kotlin_jvm_data(ctx))),
        argv = command_argv,
        inputs = _unique([classes_hash, runner_hash] + _kotlin_jvm_workspace_inputs(runtime_file_inputs) + _kotlin_jvm_data(ctx)),
        outputs = [provider["test_inventory"]] if discovery else [results, log, native_results],
        clean_paths = [provider["test_inventory"]] if discovery else [],
        create_dirs = [test_dir, test_dir + "/home"],
        cacheable = not discovery,
        env = command_env,
        toolchain_identity = tools["identity"] + "\x00kotlin_jvm_test_run.v1\x00classpath\x00" + _kotlin_jvm_classpath_separator().join(runtime_classpath),
        identifier = "kotlin_jvm_test:" + ctx["label"]["id"],
    )
    return provider

_KOTLIN_JVM_COMMON_ATTRS = [
    attr("module_name", "string", docs = "Kotlin module name. Defaults to the target name.", configurable = False),
    attr("output", "string", docs = "Output Java archive file name. Defaults to the target name with a .jar suffix.", configurable = False),
    attr("jvm_target", "string", default = "\"17\"", docs = "Java virtual machine bytecode target passed to kotlinc. With workspace local_execution_state enabled, library and binary builds can reuse Kotlin 2.4.21 Build Tools state on Linux with JDK 17 for targets 1.8, 11 and 17. Only single-fragment .kt sources producing .jar outputs without Java, friends, plugins, extra compiler options, explicit language/API versions, custom manifests or Kotlin tool overrides are supported; other modes retain stateless compilation. JVM option environment variables also disable managed reuse."),
    attr("language_version", "string", docs = "Kotlin language version passed to kotlinc."),
    attr("api_version", "string", docs = "Kotlin application programming interface version passed to kotlinc."),
    attr("kotlinc_opts", "list<string>", default = "[]", docs = "Additional kotlinc arguments."),
    attr("source_sets", "map<string, list<string>>", default = "{}", docs = "Kotlin Multiplatform source set name, such as `commonMain`, to package-relative Kotlin source patterns compiled as its own fragment so `expect` and `actual` declarations match across source sets. Sources in `srcs` outside every source set form the platform fragment, which refines every declared source set.", configurable = False),
    attr("source_set_depends_on", "map<string, list<string>>", default = "{}", docs = "Source set name to the source sets it depends on, mirroring `dependsOn` between intermediate source sets such as `nonJsMain` depending on `commonMain`.", configurable = False),
    attr("compiler_plugin_jars", "list<string>", default = "[]", docs = "Package-relative Kotlin compiler plug-in Java archives passed through -Xplugin.", configurable = False),
    attr("compiler_plugin_options", "list<string>", default = "[]", docs = "Kotlin compiler plug-in options passed through -P.", configurable = False),
    attr("data", "list<string>", default = "[]", docs = "Package-relative runtime data patterns propagated to binaries."),
    attr("kotlinc", "string", docs = "Override the kotlinc path.", configurable = False),
    attr("kotlin_home", "string", docs = "Kotlin installation root used to find the standard library.", configurable = False),
    attr("kotlin_stdlib", "string", docs = "Override the Kotlin standard library Java archive path.", configurable = False),
    attr("java_home", "string", docs = "Java runtime home exposed to kotlinc. Defaults to JAVA_HOME when available.", configurable = False),
    attr("javac", "string", docs = "Override the javac path used for Java sources and the test runner.", configurable = False),
    attr("javac_opts", "list<string>", default = "[]", docs = "Additional javac arguments for Java sources in srcs. Struo passes --release derived from jvm_target unless these set --release, -source, or -target."),
]

_KOTLIN_JVM_DEP_PROVIDERS = ["kotlin_jvm_library", "java_library"]
_KOTLIN_JVM_DEP_EDGES = [
    dep("deps", _KOTLIN_JVM_DEP_PROVIDERS, "Kotlin and Java libraries used for compilation and runtime."),
    dep("associates", ["kotlin_jvm_library"], "Kotlin friend modules whose internal declarations are visible during compilation."),
    dep("exported_deps", _KOTLIN_JVM_DEP_PROVIDERS, "Libraries compiled here and exported to downstream compile and runtime classpaths."),
    dep("provided_deps", _KOTLIN_JVM_DEP_PROVIDERS, "Libraries available for compilation but omitted from this target's runtime classpath."),
    dep("runtime_deps", _KOTLIN_JVM_DEP_PROVIDERS, "Libraries added only to this target's runtime classpath."),
]

_KOTLIN_TOOL = tool("kotlin", ["kotlinc"])
_JAVA_RUNTIME_TOOL = tool("java", ["java"])
# javac ships with the JDK, so it resolves from the same mise "java" tool as
# the runtime rather than a tool of its own. The distinct requirement keeps the
# javac executable off the classpath of targets that only need the runtime.
_JAVA_COMPILER_TOOL = tool("java", ["javac"])

_KOTLIN_JVM_RESOURCE_DIRS = attr("resource_dirs", "list<string>", default = "[]", docs = "Package-relative resource directories whose contents are copied to the JAR root.", configurable = False)

kotlin_jvm_library = target_kind(
    docs = "Compiles Kotlin, Java, or mixed sources into a Java archive with typed compile, friend, exported, provided, and runtime dependency roles.",
    attrs = _KOTLIN_JVM_COMMON_ATTRS + [
        attr("manifest", "string", docs = "Optional package-relative JAR manifest. Packages a declared classes tree with JDK 17 or newer jar and fixed timestamps.", configurable = False),
        attr("jar", "string", docs = "Override the JDK jar executable used when a manifest, resources, or versioned Java sources are declared.", configurable = False),
        _KOTLIN_JVM_RESOURCE_DIRS,
        attr("versioned_java_sources", "map<string, list<string>>", default = "{}", docs = "Java release numbers (9 and newer) to package-relative Java source patterns. Each group compiles against the base classes and is packaged under META-INF/versions.", configurable = False),
        attr("java_module_name", "string", docs = "Name declared by a versioned module-info.java. For that source group, base classes are patched into the named module and java_module_deps plus the Kotlin standard library go on the module path.", configurable = False),
    ],
    deps = _KOTLIN_JVM_DEP_EDGES + [dep("java_module_deps", _KOTLIN_JVM_DEP_PROVIDERS, "Compile-only libraries whose own JARs go on the versioned Java module path. Also declare a runtime dependency for modules needed at runtime.")],
    providers = ["kotlin_jvm_library", "java_library"],
    verbs = [verb("build", ["default", "jar"]), verb("metadata", [])],
    tools = [_KOTLIN_TOOL, _JAVA_COMPILER_TOOL],
    source_references = [
        source_reference("Buck2", "kotlin_library", "https://buck2.build/docs/prelude/rules/kotlin/kotlin_library/", "Use when adopting a Buck2 Kotlin library and its classpath roles."),
        source_reference("Bazel rules_kotlin", "kt_jvm_library", "https://github.com/bazel-contrib/rules_kotlin", "Use when adopting a Bazel Kotlin library, associates, and standard Java dependency roles."),
    ],
    examples = [
        example("kotlin-jvm-library-minimal", name = "Minimal Kotlin Java virtual machine library", use_when = "Start here for a first-party Kotlin library that emits a Java archive."),
        example("kotlin-jvm-mixed-java", name = "Kotlin library with Java sources", use_when = "Use this when Kotlin and Java sources in one module reference each other and compile together."),
    ],
    impl = _kotlin_jvm_library_impl,
)

kotlin_jvm_binary = target_kind(
    docs = "Compiles Kotlin, Java, or mixed sources into a Java archive and runs its main class through the host Java runtime.",
    attrs = _KOTLIN_JVM_COMMON_ATTRS + [
        _KOTLIN_JVM_RESOURCE_DIRS,
        attr("main_class", "string", required = True, docs = "Fully qualified Kotlin main class, such as dev.struo.hello.MainKt.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Arguments passed to the main class during struo run.", configurable = False),
        attr("jvm_flags", "list<string>", default = "[]", docs = "Flags passed to the Java virtual machine before the classpath.", configurable = False),
        attr("run_env", "map<string,string>", default = "{}", docs = "Environment variables passed to the Java runtime.", configurable = False),
        attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variable names inherited before run_env overrides.", configurable = False),
        attr("java", "string", docs = "Override the Java runtime path.", configurable = False),
    ],
    deps = _KOTLIN_JVM_DEP_EDGES,
    providers = ["kotlin_jvm_binary"],
    verbs = [
        verb("build", ["default", "jar"]),
        verb("run", ["default"], ["jar"]),
        verb("metadata", []),
    ],
    tools = [_KOTLIN_TOOL, _JAVA_RUNTIME_TOOL, _JAVA_COMPILER_TOOL],
    source_references = [
        source_reference("Bazel rules_kotlin", "kt_jvm_binary", "https://github.com/bazel-contrib/rules_kotlin", "Use when adopting a Bazel Kotlin binary and its runtime classpath."),
    ],
    examples = [
        example("kotlin-jvm-binary-minimal", name = "Minimal Kotlin Java virtual machine binary", use_when = "Use this for a runnable Kotlin main class with a local library dependency."),
    ],
    impl = _kotlin_jvm_binary_impl,
)

kotlin_jvm_test = target_kind(
    docs = "Compiles Kotlin-only, Java-only, or mixed Kotlin and Java tests for the Java virtual machine and emits normalized Struo test results.",
    attrs = _KOTLIN_JVM_COMMON_ATTRS + _JVM_COVERAGE_ATTRS + [
        attr("test_framework", "string", default = "\"reflection\"", docs = "`reflection` for convention-based tests, `junit4` for native JUnit lifecycle, rules, and runners, or `junit5` to run every JUnit Platform engine on the classpath, such as Jupiter, as Gradle's `useJUnitPlatform()` does. Declare JUnit, and for `junit5` the JUnit Platform launcher, on the runtime classpath.", configurable = False),
        attr("test_class", "string", docs = "Optional fully qualified test class or Class#method filter.", configurable = False),
        attr("args", "list<string>", default = "[]", docs = "Additional fully qualified class or Class#method filters.", configurable = False),
        attr("jvm_flags", "list<string>", default = "[]", docs = "Flags passed to the Java virtual machine before the test classpath. Tests run with `-ea`, as Gradle's Test task enables assertions by default; pass `-da` to disable them.", configurable = False),
        attr("env", "map<string,string>", default = "{}", docs = "Environment variables passed to the test runner before test_env overrides.", configurable = False),
        attr("env_inherit", "list<string>", default = "[]", docs = "Host environment variable names inherited before explicit test environment values.", configurable = False),
        attr("test_env", "map<string,string>", default = "{}", docs = "Environment variables passed to the test runner.", configurable = False),
        attr("java", "string", docs = "Override the Java runtime path.", configurable = False),
        attr("labels", "list<string>", default = "[]", docs = "Labels exposed through struo_test_info for test discovery."),
        attr("timeout_ms", "int", docs = "Optional test timeout in milliseconds.", configurable = False),
    ],
    deps = _KOTLIN_JVM_DEP_EDGES,
    providers = ["kotlin_jvm_test", "struo_test_info"],
    verbs = [verb("test", ["default", "test_results", "logs"]), verb("test-discovery", ["test_inventory"]), verb("metadata", [])],
    tools = [_KOTLIN_TOOL, _JAVA_RUNTIME_TOOL, _JAVA_COMPILER_TOOL],
    source_references = [
        source_reference("Buck2", "kotlin_test", "https://buck2.build/docs/prelude/rules/kotlin/kotlin_test/", "Use when adopting a Buck2 host-side Kotlin test and its test runner settings."),
        source_reference("Bazel rules_kotlin", "kt_jvm_test", "https://github.com/bazel-contrib/rules_kotlin", "Use when adopting a Bazel Kotlin Java virtual machine test and its runtime dependencies."),
    ],
    examples = [
        example("kotlin-jvm-test-minimal", name = "Minimal Kotlin Java virtual machine test", use_when = "Use this for host-side Kotlin tests that should emit normalized Struo test results."),
        example("kotlin-jvm-mixed-java", name = "Kotlin and Java tests", use_when = "Use this when Kotlin and Java test sources reference each other and Java test classes should be discovered."),
    ],
    impl = _kotlin_jvm_test_impl,
)

def _java_import_impl(ctx):
    jars = []
    index = 0
    for path in ctx["attr"].get("jars") or []:
        if _kotlin_jvm_is_absolute(path):
            if not host_file_exists(path):
                _diagnostic_fail("java_import_jar_not_found", "jars", "Java archive `" + path + "` does not exist on this host", "Point jars at an existing Java archive file or a package-relative pattern")
            snapshot = declare_output("jars/" + str(index) + "/" + _basename(path))
            materialize_host_file(path, snapshot, display_name = "Import " + _basename(path))
            jars.append(snapshot)
        else:
            matches = glob([path])
            if not matches:
                _diagnostic_fail("java_import_jar_not_found", "jars", "Pattern `" + path + "` matched no Java archive in package `" + ctx["label"]["package"] + "`", "Use a package-relative path or pattern that matches at least one .jar file")
            jars.extend(matches)
        index += 1
    if not jars:
        _diagnostic_fail("java_import_jars_required", "jars", "java_import needs at least one Java archive", "Add package-relative or absolute .jar paths to jars")
    jars = _unique(jars)
    runtime_deps = _kotlin_jvm_dependency_role(ctx, "runtime_deps")
    return _with_android_runtime({
        "label_id": ctx["label"]["id"],
        "target_kind": "java_import",
        "jars": jars,
        "transitive_compile_jars": _unique(jars + _kotlin_jvm_compile_jars(ctx["deps"])),
        "transitive_runtime_jars": _unique(jars + _kotlin_jvm_runtime_jars(ctx["deps"] + runtime_deps)),
        "transitive_imported_jars": _collect_transitive(ctx["deps"] + runtime_deps, "transitive_imported_jars", jars),
        "transitive_multi_release_jars": _collect_transitive(ctx["deps"] + runtime_deps, "transitive_multi_release_jars", []),
        "transitive_data": _collect_transitive(ctx["deps"] + runtime_deps, "transitive_data", []),
        "affected_inputs": _kotlin_jvm_workspace_inputs(jars),
    }, ctx["deps"] + runtime_deps)

java_import = target_kind(
    docs = "Imports prebuilt Java archives, such as Maven artifacts, as a java_library provider for Kotlin, Java, and Android consumers.",
    attrs = [
        attr("jars", "list<string>", required = True, docs = "Package-relative Java archive paths or patterns, or absolute host paths. Absolute archives are snapshotted into the build directory so their contents participate in caching.", configurable = False),
    ],
    deps = [
        dep("deps", _KOTLIN_JVM_DEP_PROVIDERS, "Libraries these archives need at compile time and runtime; propagated to consumers."),
        dep("runtime_deps", _KOTLIN_JVM_DEP_PROVIDERS, "Libraries propagated only to consumers' runtime classpaths."),
    ],
    providers = ["java_library"],
    verbs = [verb("build", ["default", "jar"])],
    source_references = [
        source_reference("Bazel", "java_import", "https://bazel.build/reference/be/java#java_import", "Use when adopting a Bazel java_import of prebuilt jars."),
        source_reference("Buck2", "prebuilt_jar", "https://buck2.build/docs/prelude/rules/java/prebuilt_jar/", "Use when adopting a Buck2 prebuilt_jar."),
    ],
    examples = [
        example("java-import-minimal", name = "Prebuilt Java archive import", use_when = "Use this when Kotlin code or tests need a prebuilt jar, such as a Maven artifact, on the classpath."),
    ],
    impl = _java_import_impl,
)
