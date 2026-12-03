def target($name): $catalog + "_" + $name;
# Targets of dependency packages end in a hash of where their package comes from.
def dependency($name): first(keys[] | select(test("^" + $catalog + "_" + $name + "_[0-9a-f]{16}$")));
# Every lowered target also waits for the package manifest and the dependency selection.
def links: .deps - [target("Manifest"), target("Selection")] | sort;
dependency("swift-log_Logging") as $logging
| dependency("swift-nio_NIOCore") as $core
| dependency("swift-nio_NIO") as $nio
| dependency("swift-nio_NIOTestUtils") as $test_utils
| dependency("swift-nio_CValidation") as $validation
| .swift_package.deps == [$catalog]
and (.[$catalog] | links) == (["VaporGraph_Development", "VaporGraph_Vapor", "VaporGraph_XCTVapor", "VaporGraph_VaporTesting"] | map(target(.)) | sort)
and .[$catalog].attrs._default_test_roots == [target("VaporGraph_VaporTests")]
and (.[target("VaporGraph_Vapor")] | links) == ([target("VaporGraph_CVaporBcrypt"), $nio, $core, $logging] | sort)
and .[target("VaporGraph_Vapor")].srcs == ["Sources/Vapor/Vapor.swift"]
and (.[target("VaporGraph_Vapor")].attrs.swift_flags | index("GRAPH_FIXTURE") != null)
and (.[$core] | links) == [$logging]
and (.[target("VaporGraph_XCTVapor")].deps | index(target("VaporGraph_VaporTestUtils")) != null)
and (.[target("VaporGraph_VaporTesting")].deps | index(target("VaporGraph_VaporTestUtils")) != null)
and (.[target("VaporGraph_VaporTests")].deps | index($test_utils) != null)
and (.[target("VaporGraph_VaporTests")].attrs.resources | index("Tests/VaporTests/Resources/file with spaces.txt") != null)
and .[dependency("swift-log_LoggingTests")].kind == "apple_test_bundle"
and .[$validation].kind == "apple_system_module"
and (.[$test_utils + "_MacroHost"].deps | index($validation) != null)
