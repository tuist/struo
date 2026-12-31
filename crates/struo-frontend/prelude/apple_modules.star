def _apple_module_scan_argv(argv, cache_path):
    # Swift 6.3's swiftc rejects `-scan-dependencies ... -o file.json` when the
    # invocation carries more than one .swift source, because it wants one output
    # per file. Whole-module mode collapses the sources into a single scan output
    # unless -num-threads makes the driver expect an output per source again.
    result = [argv[0], "-scan-dependencies", "-wmo"]
    skip = False
    remove_values = ["-o", "-emit-module-path", "-emit-module-doc-path", "-emit-objc-header-path", "-output-file-map", "-module-cache-path", "-emit-module-interface-path", "-emit-private-module-interface-path", "-Xlinker"]
    remove_flags = ["-c", "-emit-module", "-emit-library", "-emit-executable", "-emit-objc-header", "-static", "-incremental"]
    for arg in argv[1:]:
        if skip:
            skip = False
        elif arg in remove_values:
            skip = True
        elif arg in remove_flags:
            pass
        elif not arg.startswith("-") and _apple_module_scan_skips_link_input(arg):
            pass
        else:
            result.append(arg)
    return result + ["-num-threads", "0", "-disable-bridging-pch", "-module-cache-path", cache_path]

def _apple_module_scan_skips_link_input(path):
    # The scanner rejects link inputs; a static framework binary has no extension.
    for suffix in [".a", ".o", ".dylib", ".tbd"]:
        if path.endswith(suffix):
            return True
    framework = _parent_dir(path)
    return framework.endswith(".framework") and _basename(framework) == _basename(path) + ".framework"

def _apple_module_host_roots(swiftc):
    if not swiftc.get("sdk_path"):
        return []
    platform_developer = _parent_dir(_parent_dir(swiftc["sdk_path"]))
    return ([swiftc["resource_dir"]] if swiftc.get("resource_dir") else []) + [
        swiftc["sdk_path"],
        _parent_dir(_parent_dir(swiftc["swiftc_path"])) + "/lib",
        platform_developer + "/usr/lib/swift/host",
        # Platform-provided frameworks such as XCTest and Testing (including
        # `_Testing_Foundation.framework`) live under the platform's
        # `Developer/Library/Frameworks`. `apple_test_bundle` links against
        # them by passing `-F <platform>/Developer/Library/Frameworks`, and
        # the explicit-modules dependency scan then references their
        # `swiftinterface` files. Without this root the check rejects any
        # test target that uses Swift Testing or XCTest.
        platform_developer + "/Library/Frameworks",
        # The XCTest Swift overlay ships outside the framework, under
        # `Developer/usr/lib/XCTest.swiftmodule`.
        platform_developer + "/usr/lib/XCTest.swiftmodule",
    ]

def _apple_module_toolchain_identity(swiftc):
    facts = _apple_xcode_facts() if swiftc.get("toolchain") else None
    if facts:
        evidence = [facts["evidence"]["_installation"]] + [facts["evidence"][component] for component in swiftc["toolchain"]["components"]]
        return "struo.apple.modules.facts.v1\x00" + content_sha256(_json_encode([swiftc["identity"], evidence]))
    identities = [
        swiftc["identity"],
        host_file_sha256(swiftc["swiftc_path"]),
        host_file_sha256(_parent_dir(swiftc["swiftc_path"]) + "/swift-frontend"),
    ]
    for directory in _apple_module_host_roots(swiftc):
        if host_path_exists(directory):
            identities.append(host_tree_sha256(directory))
    for executable in [
        _parent_dir(swiftc["swiftc_path"]) + "/swift-plugin-server",
        _parent_dir(_parent_dir(swiftc["sdk_path"])) + "/usr/bin/swift-plugin-server",
    ]:
        if host_file_exists(executable):
            identities.append(host_file_sha256(executable))
    return "struo.apple.modules.v1\x00" + content_sha256(_json_encode(identities))

# SwiftDriver 6.3's Options.swift: swiftc options that consume one separate operand.
# For joined-or-separate options, only the bare spelling consumes the next token.
_APPLE_SWIFT_DRIVER_ONE_OPERAND = {flag: True for flag in ("""
-D -F -Fsystem -I -Isystem -L -Werror -Wwarning -Xcc -Xclang-linker -Xfrontend -Xlinker -Xlinker-driver
-Xllvm -access-notes-path -allow-availability-platforms -allowable-client -api-diff-data-dir
-api-diff-data-file -assert-config -block-availability-platforms -build-id -cas-fs-escape -cas-path
-cas-plugin-option -cas-plugin-path -clang-build-session-file -clang-scanner-module-cache-path
-clang-target -clang-target-variant -compare-to-baseline-path -const-gather-protocols-list
-coverage-prefix-map -debug-module-path -debug-prefix-map -default-isolation
-define-always-enabled-availability-domain -define-availability -define-disabled-availability-domain
-define-dynamic-availability-domain -define-enabled-availability-domain
-dependency-scan-serialize-diagnostics-path -diagnostic-style -digester-breakage-allowlist-path
-digester-mode -disable-experimental-feature -disable-upcoming-feature -driver-batch-count
-driver-batch-seed -driver-batch-size-limit -driver-filelist-threshold -driver-use-frontend-path
-dump-ast-format -dump-migration-states-dir -dump-scope-maps -e -embed-tbd-for-module
-emit-api-descriptor-path -emit-clang-header-min-access -emit-clang-header-path -emit-const-values-path
-emit-digester-baseline-path -emit-loaded-module-trace-path -emit-module-dependencies-path
-emit-module-interface-path -emit-module-path -emit-module-serialize-diagnostics-path
-emit-module-source-info-path -emit-module-summary-path -emit-objc-header-path
-emit-package-module-interface-path -emit-parseable-module-interface-path
-emit-private-module-interface-path -emit-symbol-graph-dir -emit-tbd-path
-emit-variant-api-descriptor-path -emit-variant-module-interface-path -emit-variant-module-path
-emit-variant-module-source-info-path -emit-variant-package-module-interface-path
-emit-variant-private-module-interface-path -enable-experimental-feature -enable-upcoming-feature
-explain-module-dependency -explain-module-dependency-detailed -export-as -external-plugin-path
-file-compilation-dir -file-prefix-map -framework -gcc-toolchain
-generated-header-underlying-module-include-base -import-bridging-header -import-objc-header -import-pch
-in-process-plugin-server-path -incremental-dependency-scan-cache-path -indent-width -index-file-path
-index-store-path -index-unit-output-path -interface-compiler-version -internal-import-bridging-header
-internal-import-pch -ipi-clang-module -ir-output-dir -l -language-mode -libc -library-level
-line-range -load-plugin-executable -load-plugin-library -load-resolved-plugin -locale -localization-path
-lto-library -min-runtime-version -min-swift-runtime-version -module-abi-name -module-alias
-module-cache-path -module-link-name -module-name -num-threads -o -output-file-map
-package-description-version -package-name -pch-output-dir -plugin-path -project-name -public-module-name
-register-module-dependency -require-explicit-availability-target -resource-dir
-runtime-compatibility-version -save-optimization-record-passes -save-optimization-record-path
-scanner-cas-fs -scanner-prefix-map -scanner-prefix-map-sdk -scanner-prefix-map-toolchain -sdk
-sdk-module-cache-path -serialize-breaking-changes-path -serialize-diagnostics-path -sil-output-dir
-solver-shrink-unsolved-threshold -stats-output-dir -swift-version
-symbol-graph-allow-availability-platforms -symbol-graph-block-availability-platforms
-symbol-graph-minimum-access-level -sysroot -tab-width -target -target-arch-variant -target-cpu
-target-min-inlining-version -target-variant -tools-directory -typo-correction-limit -user-module-version
-value-recursion-threshold -vfsoverlay -visualc-tools-root -visualc-tools-version -windows-sdk-root
-windows-sdk-version -working-directory
""").replace("\n", " ").split(" ") if flag}

_APPLE_SWIFT_DEBUG_LEVELS = ["-g", "-gnone", "-gline-tables-only", "-gdwarf-types"]

def _apple_swift_debug_level(flags):
    driver = ""
    frontend = ""
    skip = 0
    for i in range(len(flags)):
        flag = flags[i]
        if skip:
            skip -= 1
        elif flag == "--":
            break
        elif flag == "-Xfrontend" and i + 1 < len(flags):
            if flags[i + 1] in _APPLE_SWIFT_DEBUG_LEVELS:
                frontend = flags[i + 1]
            skip = 1
        elif flag == "-scanner-prefix-map-paths":
            skip = 2
        elif flag in _APPLE_SWIFT_DRIVER_ONE_OPERAND:
            skip = 1
        elif flag in _APPLE_SWIFT_DEBUG_LEVELS:
            driver = flag
    # SwiftDriver forwards -Xfrontend options after its own debug level.
    return frontend or driver

def _apple_swift_driver_job_value(argv, start = 1):
    # SwiftDriver defines -j as joined-or-separate and reads its last value.
    value = None
    skip = 0
    for i in range(start, len(argv)):
        arg = argv[i]
        if skip:
            skip -= 1
        elif arg == "--":
            break
        elif arg in _APPLE_SWIFT_DRIVER_ONE_OPERAND:
            skip = 1
        elif arg == "-scanner-prefix-map-paths":
            skip = 2
        elif arg == "-j":
            value = argv[i + 1] if i + 1 < len(argv) else ""
            skip = 1
        elif arg.startswith("-j"):
            value = arg[2:]
    return value

def _apple_swift_driver_jobs(argv):
    value = _apple_swift_driver_job_value(argv) or ""
    if value.startswith("+"):
        value = value[1:]
    if not value or not all([digit in "0123456789" for digit in value.elems()]):
        return 1
    jobs = int(value)
    # Let swiftc diagnose out-of-range or nonpositive job counts itself.
    return jobs if 1 <= jobs and jobs <= 9223372036854775807 else 1

def _apple_swift_action(ctx, attrs, swiftc, deps, incremental = None, module_products = None, module_reuse = None, **action):
    if attrs.get("dependency_check") not in [None, "off", "error"]:
        fail("dependency_check must be off or error")
    if attrs.get("dependency_check") == "error" and not attrs.get("explicit_modules"):
        fail("dependency_check = error requires explicit_modules = true")
    # Like rules_swift, record paths relative to the execution root so objects
    # and modules are identical across checkouts. A `.swiftmodule` would also
    # serialize absolute search paths, which the prefix map does not rewrite,
    # so they are left out, as rules_swift does. Debug info would also point at
    # the Clang module cache, whose hash depends on the checkout; rules_swift
    # drops those breadcrumbs too, and LLDB rebuilds the modules it needs.
    argv = action["argv"] + ["-debug-prefix-map", execution_path("") + "=."]
    if "-no-clang-module-breadcrumbs" not in argv:
        argv = argv + ["-Xfrontend", "-no-clang-module-breadcrumbs"]
    if "-file-compilation-dir" not in argv:
        argv = argv + ["-file-compilation-dir", "."]
    if "-serialize-debugging-options" not in argv and "-no-serialize-debugging-options" not in argv:
        argv = argv + ["-Xfrontend", "-no-serialize-debugging-options"]
    # The Linux Swift driver doesn't infer the ABI descriptor path from the module path.
    if _apple_execution_os() == "linux" and "-emit-abi-descriptor-path" not in argv:
        for output in action["outputs"]:
            if output.endswith(".abi.json"):
                argv.extend(["-Xfrontend", "-emit-abi-descriptor-path", "-Xfrontend", output])
    action["argv"] = argv
    if "-profile-coverage-mapping" in action["argv"]:
        action["argv"] = action["argv"] + ["-coverage-prefix-map", execution_path("") + "=."]
    action["inputs"] = _unique(action["inputs"] + _collect_transitive(deps, "transitive_plugin_resource_inputs", []) + _apple_sdk_inputs())
    if not (action.get("env") or {}).get("SWIFTC_MAXIMUM_DETERMINISM"):
        jobs = _apple_swift_driver_jobs(argv)
        if jobs > 1:
            resources = dict(action.get("resources") or {})
            resources["cpu_slots"] = jobs
            action["resources"] = resources
    if "requires_toolchain" not in action:
        action["requires_toolchain"] = _apple_requires(swiftc)
    if attrs.get("_untracked_header_links"):
        action["cacheable"] = False
    if not attrs.get("explicit_modules"):
        if action.get("cacheable", True):
            action = _apple_incremental_action(ctx, attrs, swiftc, action, incremental)
        # Declare the helper before code generation so both jobs can start together.
        helper = None
        if module_products and action.get("local_state"):
            helper = _apple_module_helper(swiftc, argv, incremental[0], module_products, action["local_state"]["compatibility"])
        if module_reuse:
            _apple_reuse_framework_module(ctx, action, *module_reuse)
        run_action(**action)
        return (action["outputs"], helper)
    # Textual interfaces retain their own Swift deployment target, but must
    # import the same Clang modules as the main compilation.
    for target_flag, clang_flag in [("-target", "-clang-target"), ("-target-variant", "-clang-target-variant")]:
        target = ""
        for index in range(len(action["argv"]) - 1):
            if action["argv"][index] == target_flag:
                target = action["argv"][index + 1]
        if target and clang_flag not in action["argv"]:
            action["argv"] = action["argv"] + ["-Xfrontend", clang_flag, "-Xfrontend", target]
    identity = _apple_module_toolchain_identity(swiftc)
    cache_path = ".struo/out/modules/" + content_sha256(identity)
    scan = declare_output("ModuleScans/" + action["identifier"] + ".json")
    scan_cache = scan + ".cache"
    scan_argv = _apple_module_scan_argv(action["argv"], scan_cache) + ["-o", scan]
    run_action(
        display_name = "Scan Swift module dependencies · " + (ctx["label"].get("name") or ctx["label"]["id"]),
        cacheable = action.get("cacheable", True),
        source_files = _action_source_files(action["inputs"]),
        argv = scan_argv,
        inputs = action["inputs"],
        outputs = [scan],
        clean_paths = [scan_cache],
        create_dirs = [scan_cache],
        env = action.get("env") or swiftc["env"],
        requires_toolchain = action["requires_toolchain"],
        toolchain_identity = identity,
        identifier = "module_scan_" + action["identifier"],
    )
    direct_modules = {}
    declared_deps = attrs.get("_declared_deps")
    declared_ids = {_resolve_dep_ref(ref, ctx["label"]["package"]): True for ref in declared_deps} if declared_deps != None else None
    for dep in deps:
        if declared_ids != None and dep.get("label_id") not in declared_ids:
            continue
        name = dep.get("module_name") or dep.get("framework_module_name")
        if name:
            direct_modules[name] = dep.get("label_id") or name
    own_module = ""
    for index in range(len(action["argv"]) - 1):
        if action["argv"][index] == "-module-name":
            own_module = action["argv"][index + 1]
    expand_actions(
        implementation = "apple_explicit_module_plan",
        inputs = _unique([scan] + action["inputs"]),
        outputs = action["outputs"],
        args = {
            "scan": scan,
            "action": action,
            "compiler": swiftc["swiftc_path"],
            "identity": identity,
            "host_roots": _apple_module_host_roots(swiftc),
            "cache_path": cache_path,
            "scan_cache": scan_cache,
            "direct_modules": direct_modules,
            "module_name": own_module,
            "dependency_check": attrs.get("dependency_check") or "off",
        },
    )

def _apple_scan_key(reference):
    for kind in ["swift", "clang", "swiftPrebuiltExternal", "swiftPlaceholder"]:
        if kind in reference:
            return kind + ":" + reference[kind]
    fail("unsupported compiler module reference: " + _json_encode(reference))

def _apple_scan_records(scan):
    entries = scan.get("modules") or []
    if len(entries) % 2:
        fail("compiler dependency scan contains an incomplete module record")
    records = {}
    for index in range(0, len(entries), 2):
        reference = entries[index]
        key = _apple_scan_key(reference)
        if key in records:
            fail("compiler dependency scan contains duplicate module " + key)
        records[key] = {"reference": reference, "record": entries[index + 1]}
    return records

def _apple_module_input(path):
    if path.startswith("/"):
        path = _apple_normalize_absolute_path(path)
    if ".." in path.split("/"):
        fail("compiler module path escaped the workspace: " + path)
    root = workspace_root() + "/"
    if path.startswith(root):
        return path[len(root):]
    if path.startswith("/"):
        return ""
    return path

def _apple_normalize_absolute_path(path):
    # SDK module maps reference headers as `Headers/../Frameworks/...`.
    parts = []
    for part in path.split("/"):
        if part == "" or part == ".":
            continue
        if part == "..":
            if parts:
                parts.pop()
            continue
        parts.append(part)
    return "/" + "/".join(parts)

def _apple_module_record_details(entry):
    kind = _apple_scan_key(entry["reference"]).split(":")[0]
    return (entry["record"].get("details") or {}).get(kind) or {}

def _apple_check_module_dependencies(ctx, records, main):
    args = ctx["args"]
    mode = args["dependency_check"]
    if mode not in ["off", "error"]:
        fail("dependency_check must be off or error")
    if mode == "off":
        return
    imported = _apple_module_record_details(main).get("sourceImportedDependencies")
    if imported == None:
        fail("selected compiler does not report source imports for dependency checking")
    for reference in imported:
        key = _apple_scan_key(reference)
        entry = records.get(key)
        if not entry:
            fail("dependency scan did not describe imported module " + key)
        name = key.split(":")[1]
        record = entry["record"]
        details = _apple_module_record_details(entry)
        path = details.get("moduleInterfacePath") or details.get("compiledModulePath") or details.get("moduleMapPath") or record.get("modulePath") or ""
        if _apple_module_input(path) and name not in args["direct_modules"] and name != ctx["args"].get("module_name"):
            return {
                "code": "undeclared_module_dependency",
                "message": ctx["label"]["id"] + " imports undeclared module " + name,
                "target": ctx["label"]["id"],
                "attribute": "deps",
                "repairs": ["Add " + name + " to this target's dependencies in its native manifest or struo.star"],
            }

def _apple_check_module_inputs(ctx, records):
    roots = ctx["args"].get("host_roots") or []
    # A deferred plan must observe even missing roots for the build receipt.
    # Target analysis can replay their existence without registering the paths.
    for root in roots:
        host_path_exists(root)
    for entry in records.values():
        record = entry["record"]
        details = _apple_module_record_details(entry)
        paths = list(record.get("sourceFiles") or [])
        paths.extend((details.get("bridgingHeader") or {}).get("sourceFiles") or [])
        for field in ["moduleInterfacePath", "moduleMapPath", "compiledModulePath"]:
            if details.get(field):
                paths.append(details[field])
        for path in paths:
            if ctx["args"].get("scan_cache") and _apple_module_input(path).startswith(ctx["args"]["scan_cache"] + "/"):
                return _apple_scan_artifact_diagnostic(ctx, path)
        if record.get("modulePath"):
            paths.append(record["modulePath"])
        for path in paths:
            if path.startswith("/"):
                path = _apple_normalize_absolute_path(path)
            if not _apple_module_input(path) and path.startswith("/"):
                # Keep the scan path in the build receipt even if the lexical root matches.
                exists = host_path_exists(path)
                if any([path.startswith(root + "/") for root in roots]):
                    continue
                if not exists or not any([host_path_exists(root) and host_path_is_within(path, root) for root in roots]):
                    return {
                        "code": "untracked_host_module_input",
                        "message": "Explicit module input is outside the workspace and identified toolchain: " + path,
                        "target": ctx["label"]["id"],
                        "attribute": "explicit_modules",
                        "repairs": ["Move the dependency into the workspace or disable explicit_modules for this target"],
                    }

def _apple_scan_artifact_diagnostic(ctx, path):
    return {
        "code": "unsupported_module_scan_artifact",
        "message": "Compiler module planning requires an untracked scan-cache artifact: " + path,
        "target": ctx["label"]["id"],
        "attribute": "explicit_modules",
        "repairs": ["Use workspace-owned module interfaces and headers, or disable explicit_modules for this target"],
    }

def apple_explicit_module_plan(ctx):
    args = ctx["args"]
    workspace_prefix = workspace_root() + "/"
    scan_cache = args["scan_cache"]
    absolute_scan_cache = workspace_prefix + scan_cache
    scan = json_decode(host_file_read(workspace_prefix + args["scan"]))
    records = _apple_scan_records(scan)
    main_key = "swift:" + scan["mainModuleName"]
    main = records.get(main_key)
    if not main:
        fail("compiler dependency scan is missing its main module")
    diagnostic = _apple_check_module_inputs(ctx, records)
    if diagnostic:
        return diagnostic
    diagnostic = _apple_check_module_dependencies(ctx, records, main)
    if diagnostic:
        return diagnostic
    remaining = dict(records)
    remaining.pop(main_key)
    completed = {}
    completed_module_maps = {}
    module_identities = {}
    replacements = {}
    bridging_modules = (_apple_module_record_details(main).get("bridgingHeader") or {}).get("moduleDependencies") or []
    descriptions = []
    module_inputs = []
    parent_inputs = {path: True for path in args["action"]["inputs"]}
    hmap_dirs = {_parent_dir(path): True for path in parent_inputs if path.endswith(".hmap")}
    for _ in range(len(remaining) + 1):
        ready = []
        for key, entry in remaining.items():
            dependencies = [_apple_scan_key(ref) for ref in entry["record"].get("directDependencies") or []]
            if all([dep in completed for dep in dependencies]):
                ready.append(key)
        if not ready:
            break
        for key in ready:
            entry = remaining.pop(key)
            record = entry["record"]
            details = _apple_module_record_details(entry)
            kind, name = key.split(":")
            path = record.get("modulePath") or details.get("compiledModulePath")
            if not path:
                fail("compiler dependency scan has no module path for " + key)
            inputs = []
            dependency_identities = []
            dependency_maps = []
            for reference in record.get("directDependencies") or []:
                inputs.extend(completed[_apple_scan_key(reference)])
                dependency_identities.append(module_identities[_apple_scan_key(reference)])
                dependency_maps.extend(completed_module_maps[_apple_scan_key(reference)])
            dependency_maps = _unique(dependency_maps)
            dependency_modules = list(inputs)
            modulemap = (details.get("moduleMapPath") or "") if kind == "clang" else ""
            if modulemap:
                modulemap = _apple_module_input(modulemap) or modulemap
            source_identities = []
            for source in (record.get("sourceFiles") or []) + ([details["moduleInterfacePath"]] if details.get("moduleInterfacePath") else []) + ([modulemap] if modulemap else []):
                local = _apple_module_input(source)
                if local and local not in inputs:
                    inputs.append(local)
                    source_identities.append([local, host_file_sha256(workspace_root() + "/" + local)])
            inputs.extend([path for path in dependency_maps if not path.startswith("/")])
            command = details.get("commandLine") or []
            if kind in ["swift", "clang"] and command:
                command = list(command)
                for index in range(len(command) - 1):
                    if command[index] == "-iquote":
                        value_index = index + (2 if command[index + 1] == "-Xcc" else 1)
                        if value_index == len(command):
                            continue
                        search_path = command[value_index]
                        local = _apple_module_input(search_path) if search_path.startswith("/") else search_path
                        if local and (local in parent_inputs or local in hmap_dirs):
                            command[value_index] = local
                        if local in parent_inputs and local not in inputs:
                            inputs.append(local)
                            source_identities.append([local, host_file_sha256(workspace_prefix + local)])
                path = _apple_module_input(path)
                if not path.startswith(scan_cache + "/"):
                    fail("compiler module output escaped its declared cache directory: " + path)
                normalized = []
                for index, arg in enumerate(command):
                    if arg == workspace_root() and ((index > 0 and command[index - 1] == "-working-directory") or (index >= 2 and command[index - 2:index] == ["-working-directory", "-Xcc"])):
                        arg = "."
                    if arg.startswith("-fdebug-prefix-map=" + workspace_root() + "="):
                        arg = "-fdebug-prefix-map=" + execution_path("") + arg[len("-fdebug-prefix-map=" + workspace_root()):]
                    if scan_cache in arg:
                        arg = arg.replace(absolute_scan_cache, scan_cache)
                        for old, new in replacements.items():
                            arg = arg.replace(old, new)
                        arg = arg.replace(path, "{module_output}")
                        if scan_cache in arg:
                            return _apple_scan_artifact_diagnostic(ctx, arg)
                    normalized.append(arg)
                if kind == "clang" and "-fmodule-file-home-is-cwd" not in normalized:
                    normalized.extend(["-Xcc", "-fmodule-file-home-is-cwd"])
                # Eager maps keep relocatable umbrella modules loadable on affected compilers.
                for dependency_map in dependency_maps:
                    flag = "-fmodule-map-file=" + dependency_map
                    if flag not in normalized:
                        normalized.extend(["-Xcc", flag])
                module_identity = content_sha256(_json_encode([args["identity"], normalized, source_identities, dependency_identities, args["action"].get("env") or {}]))
                module_dir = args["cache_path"] + "/" + module_identity
                output = module_dir + "/" + name + (".pcm" if kind == "clang" else ".swiftmodule")
                replacements[path] = output
                command = [arg.replace("{module_output}", output) for arg in normalized]
                path = output
                run_action(
                    display_name = "Compile " + ("Clang" if kind == "clang" else "Swift") + " module · " + name,
                    cacheable = args["action"].get("cacheable", True),
                    source_files = _action_source_files(_unique(inputs)),
                    argv = [args["compiler"]] + command,
                    inputs = _unique(inputs),
                    outputs = [path],
                    clean_paths = [module_dir + "/scratch"],
                    create_dirs = [module_dir, module_dir + "/scratch"],
                    env = args["action"].get("env") or {},
                    requires_toolchain = args["action"].get("requires_toolchain"),
                    toolchain_identity = args["identity"],
                    depends_on_prior_actions = False,
                    identifier = "explicit_module_" + _basename(path),
                )
            else:
                local = _apple_module_input(path)
                module_identity = content_sha256(_json_encode([args["identity"], path, host_file_sha256(workspace_root() + "/" + local) if local else ""]))
            module_identities[key] = module_identity
            local = _apple_module_input(path)
            if local:
                inputs.append(local)
                module_inputs.append(local)
            completed[key] = _unique(dependency_modules + ([local] if local else []))
            completed_module_maps[key] = _unique(dependency_maps + ([modulemap] if modulemap else []))
            description = {"moduleName": name, "isFramework": details.get("isFramework") or False}
            if kind == "clang":
                description["clangModulePath"] = path
                description["isBridgingHeaderDependency"] = details.get("isBridgingHeaderDependency") or name in bridging_modules or {"clang": name} in bridging_modules
                if _apple_module_input(modulemap):
                    description["clangModuleMapPath"] = _apple_module_input(modulemap)
            else:
                description["modulePath"] = path
            descriptions.append(description)
    if remaining:
        fail("compiler dependency scan has cyclic or unresolved modules: " + ", ".join(sorted(remaining.keys())))
    module_map = declare_output("ModuleScans/" + args["action"]["identifier"] + "-modules.json")
    write_path(module_map, _json_encode(descriptions))
    action = dict(args["action"])
    bridging_header = _apple_module_record_details(main).get("bridgingHeader") or {}
    bridge_inputs = [_apple_module_input(path) for path in bridging_header.get("sourceFiles") or []]
    action["argv"] = action["argv"] + [
        "-disable-bridging-pch",
        "-Xfrontend", "-explicit-swift-module-map-file", "-Xfrontend", module_map,
        "-Xfrontend", "-disable-implicit-swift-modules",
        "-Xcc", "-fno-implicit-modules", "-Xcc", "-fno-implicit-module-maps",
    ]
    eager_maps = _unique([path for paths in completed_module_maps.values() for path in paths])
    for path in eager_maps:
        flag = "-fmodule-map-file=" + path
        if flag not in action["argv"]:
            action["argv"] = action["argv"] + ["-Xcc", flag]
    action["inputs"] = _unique(action["inputs"] + module_inputs + [path for path in bridge_inputs if path] + [path for path in eager_maps if not path.startswith("/")] + [module_map])
    action["toolchain_identity"] = args["identity"]
    run_action(**action)
