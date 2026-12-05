#!/usr/bin/env python3
import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from dataclasses import dataclass
import json
from pathlib import Path
import platform
import plistlib
import shutil
import subprocess
import tempfile
import xml.etree.ElementTree as ET


TIERS = {"smoke": 10, "medium": 100, "large": 300, "extra-large": 600}
SOURCES_PER_FRAMEWORK = 8
APP = "BenchmarkApp"
TESTS = "BenchmarkTests"
EXTENSIONS = ("ShareExtension", "NotificationExtension")
LEAF_EDIT = Path(f"{APP}/Caption.swift")
CORE_EDIT = Path("Module000/Value.swift")
MARKER = "BENCHMARK_{kind}_{revision:04d}"
SIMULATOR_MINIMUM = "17.0"
ATTACHED_LIBRARY = "compression"


@dataclass(frozen=True)
class Shapes:
    prebuilt_frameworks: int = 0
    external_prebuilts: bool = False
    projects: int = 1
    objc_sources: int = 0
    attached_library: bool = False


def positive_count(value):
    count = int(value)
    if count < 1:
        raise argparse.ArgumentTypeError("count must be positive")
    return count


def add_shape_arguments(parser):
    parser.add_argument("--prebuilt-frameworks", type=positive_count, default=0,
                        help="compile N local Swift XCFrameworks before building the workspace", metavar="N")
    parser.add_argument("--external-prebuilts", action="store_true",
                        help="reference generated XCFrameworks by absolute path outside the workspace")
    parser.add_argument("--projects", type=positive_count, default=1,
                        help="spread source frameworks across N projects in one workspace", metavar="N")
    parser.add_argument("--objc-sources", type=positive_count, default=0,
                        help="add N Objective-C files of uneven compile cost to the app", metavar="N")
    parser.add_argument("--attached-library", action="store_true",
                        help="link an attached -lNAME operand in the app target")


def shape_arguments(parser, args):
    if args.external_prebuilts and not args.prebuilt_frameworks:
        parser.error("--external-prebuilts requires --prebuilt-frameworks")
    if args.projects > TIERS[args.tier]:
        parser.error(f"--projects cannot exceed the {TIERS[args.tier]} source frameworks in the {args.tier} tier")
    return Shapes(args.prebuilt_frameworks, args.external_prebuilts, args.projects, args.objc_sources,
                  args.attached_library)


def marker(kind, revision):
    return MARKER.format(kind=kind, revision=revision)


def modules(count):
    return [f"Module{i:03d}" for i in range(count)]


def prebuilt_names(count):
    return [f"BinaryModule{i:03d}" for i in range(count)]


def objc_classes(count):
    return [f"BenchmarkTile{i:03d}" for i in range(count)]


def write(path, text):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


def write_plist(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(plistlib.dumps(value, sort_keys=False))


class Project:
    def __init__(self, name, namespace, owners):
        self.name = name
        self.namespace = namespace
        self.owners = owners
        self.objects = {}
        self.sources = []
        self.products = {}
        self.targets = {}
        self.binaries = {}
        self.project_refs = {}
        self.remote_products = {}
        self.project = self.add("PBXProject")

    def add(self, isa, **fields):
        identifier = f"{self.namespace:04X}{len(self.objects) + 1:020X}"
        self.objects[identifier] = {"isa": isa, **fields}
        return identifier

    def configuration(self, **settings):
        return self.add("XCConfigurationList", defaultConfigurationIsVisible="0", defaultConfigurationName="Debug",
                        buildConfigurations=[self.add("XCBuildConfiguration", name="Debug", buildSettings=settings)])

    def file(self, path, file_type, *, source_tree="<group>"):
        ref = self.add("PBXFileReference", path=str(path), lastKnownFileType=file_type, sourceTree=source_tree)
        self.sources.append(ref)
        return ref

    def phase(self, phase, refs, **fields):
        return self.add(f"PBX{phase}BuildPhase", buildActionMask="2147483647", runOnlyForDeploymentPostprocessing="0",
                        files=[self.add("PBXBuildFile", fileRef=ref, **settings) for ref, settings in refs], **fields)

    def project_reference(self, remote):
        if remote not in self.project_refs:
            file = self.file(f"{remote.name}.xcodeproj", "wrapper.pb-project")
            group = self.add("PBXGroup", name="Products", sourceTree="<group>", children=[])
            self.project_refs[remote] = {"ProjectRef": file, "ProductGroup": group}
        return self.project_refs[remote]

    def product(self, name):
        if name in self.products:
            return self.products[name]
        if name in self.binaries:
            return self.binaries[name]
        if name not in self.remote_products:
            remote = self.owners[name]
            reference = self.project_reference(remote)
            remote_product = remote.products[name]
            product = remote.objects[remote_product]
            proxy = self.add("PBXContainerItemProxy", containerPortal=reference["ProjectRef"], proxyType="2",
                             remoteGlobalIDString=remote_product, remoteInfo=name)
            ref = self.add("PBXReferenceProxy", fileType=product["explicitFileType"], path=product["path"],
                           remoteRef=proxy, sourceTree="BUILT_PRODUCTS_DIR")
            self.objects[reference["ProductGroup"]]["children"].append(ref)
            self.remote_products[name] = ref
        return self.remote_products[name]

    def dependency(self, name):
        remote = self.owners[name]
        target = remote.targets[name]
        portal = self.project if remote is self else self.project_reference(remote)["ProjectRef"]
        proxy = self.add("PBXContainerItemProxy", containerPortal=portal, proxyType="1",
                         remoteGlobalIDString=target, remoteInfo=name)
        if remote is self:
            return self.add("PBXTargetDependency", target=target, targetProxy=proxy)
        return self.add("PBXTargetDependency", name=name, targetProxy=proxy)

    def target(self, name, kind, extension, file_type, *, sources, resources=(), dependencies=(),
               links=(), embedded_frameworks=(), embedded_extensions=(), source_flags=None, **settings):
        phases = [self.phase("Sources", [
            (source, {"settings": {"COMPILER_FLAGS": source_flags[source]}} if source_flags and source in source_flags else {})
            for source in sources
        ])]
        if links:
            phases.append(self.phase("Frameworks", [(self.product(link), {}) for link in links]))
        if resources:
            phases.append(self.phase("Resources", [(r, {}) for r in resources]))
        for products, destination, title in (
            (embedded_frameworks, "10", "Embed Frameworks"), (embedded_extensions, "13", "Embed App Extensions"),
        ):
            if products:
                phases.append(self.phase("CopyFiles", [
                    (self.product(product), {"settings": {"ATTRIBUTES": ["CodeSignOnCopy", "RemoveHeadersOnCopy"]}})
                    for product in products
                ], dstPath="", dstSubfolderSpec=destination, name=title))
        self.products[name] = self.add("PBXFileReference", explicitFileType=file_type,
                                       path=f"{name}.{extension}", sourceTree="BUILT_PRODUCTS_DIR")
        bundle_name = f"{APP}.{name}" if kind == "app-extension" else name
        self.targets[name] = self.add(
            "PBXNativeTarget", name=name, productName=name, productReference=self.products[name],
            productType=f"com.apple.product-type.{kind}", buildPhases=phases, buildRules=[],
            dependencies=[self.dependency(dep) for dep in dependencies],
            buildConfigurationList=self.configuration(
                PRODUCT_NAME="$(TARGET_NAME)", PRODUCT_BUNDLE_IDENTIFIER=f"org.example.benchmark.{bundle_name}",
                GENERATE_INFOPLIST_FILE="YES", MARKETING_VERSION="1.0", CURRENT_PROJECT_VERSION="1", **settings),
        )
        self.owners[name] = self

    def save(self, root):
        products = self.add("PBXGroup", name="Products", sourceTree="<group>", children=list(self.products.values()))
        main = self.add("PBXGroup", sourceTree="<group>", children=[*self.sources, products])
        self.objects[self.project].update(
            mainGroup=main, productRefGroup=products, compatibilityVersion="Xcode 14.0", projectDirPath="", projectRoot="",
            developmentRegion="en", knownRegions=["en", "Base"], targets=list(self.targets.values()),
            buildConfigurationList=self.configuration(
                SDKROOT="iphonesimulator", SUPPORTED_PLATFORMS="iphonesimulator",
                IPHONEOS_DEPLOYMENT_TARGET=SIMULATOR_MINIMUM,
                TARGETED_DEVICE_FAMILY="1,2", ONLY_ACTIVE_ARCH="YES", ARCHS="$(NATIVE_ARCH_ACTUAL)",
                CODE_SIGN_IDENTITY="-", SWIFT_VERSION="5.0", SWIFT_OPTIMIZATION_LEVEL="-Onone",
                GCC_OPTIMIZATION_LEVEL="0", CLANG_ENABLE_MODULES="YES", CLANG_ENABLE_OBJC_ARC="YES",
                DEBUG_INFORMATION_FORMAT="dwarf", ENABLE_DEBUG_DYLIB="NO", COMPILATION_CACHE_ENABLE_CACHING="NO",
            ),
        )
        if self.project_refs:
            self.objects[self.project]["projectReferences"] = list(self.project_refs.values())
        write_plist(root / f"{self.name}.xcodeproj/project.pbxproj", {
            "archiveVersion": "1", "classes": {}, "objectVersion": "56", "objects": self.objects, "rootObject": self.project,
        })

    def save_workspace(self, root, projects):
        workspace = ET.Element("Workspace", version="1.0")
        for project in projects:
            ET.SubElement(workspace, "FileRef", location=f"group:{project.name}.xcodeproj")
        write_xml(root / f"{APP}.xcworkspace/contents.xcworkspacedata", workspace)
        scheme = ET.Element("Scheme", version="1.7")
        build = ET.SubElement(scheme, "BuildAction", parallelizeBuildables="YES", buildImplicitDependencies="NO")
        entries = ET.SubElement(build, "BuildActionEntries")
        for name, product in ((APP, f"{APP}.app"), (TESTS, f"{TESTS}.xctest")):
            entry = ET.SubElement(entries, "BuildActionEntry", buildForTesting="YES", buildForRunning="YES",
                                  buildForProfiling="NO", buildForArchiving="NO", buildForAnalyzing="NO")
            self.buildable(entry, name, product)
        test = ET.SubElement(scheme, "TestAction", buildConfiguration="Debug")
        testable = ET.SubElement(ET.SubElement(test, "Testables"), "TestableReference", skipped="NO")
        self.buildable(testable, TESTS, f"{TESTS}.xctest")
        write_xml(root / f"{APP}.xcodeproj/xcshareddata/xcschemes/{APP}.xcscheme", scheme)

    def buildable(self, element, name, product):
        ET.SubElement(element, "BuildableReference", BuildableIdentifier="primary", BlueprintIdentifier=self.targets[name],
                      BuildableName=product, BlueprintName=name, ReferencedContainer=f"container:{APP}.xcodeproj")


def write_xml(path, element):
    path.parent.mkdir(parents=True, exist_ok=True)
    ET.indent(element, space="   ")
    ET.ElementTree(element).write(path, encoding="utf-8", xml_declaration=True)


def leaf_source(revision):
    return f'func caption() -> String {{ "{marker("LEAF", revision)}" }}\n'


def core_source(revision):
    return (f'public func coreCaption() -> String {{ "{marker("CORE", revision)}" }}\n'
            'public func value() -> Int { part1(0) }\n')


def add_framework(root, project, names, index):
    name = names[index]
    if index == 0:
        deps = []
        source = core_source(0)
    else:
        group, lane = divmod(index, 10)
        if group < 3:
            deps = [names[0 if group == 0 else lane]]
        else:
            deps = [names[10 + lane + 10 * (group % 2)]]
        source = (f"import {deps[0]}\n\n"
                  f"public func value() -> Int {{ part1({deps[0]}.value() &+ {index}) }}\n")
    value = Path(name) / "Value.swift"
    write(root / value, source)
    sources = [project.file(value, "sourcecode.swift")]
    for number in range(1, SOURCES_PER_FRAMEWORK):
        path = Path(name) / f"Part{number}.swift"
        result = f"(1...{16 + number}).reduce(seed) {{ ($0 &* 31) ^ ($1 + {index}) }}"
        if number + 1 < SOURCES_PER_FRAMEWORK:
            result = f"part{number + 1}({result})"
        write(root / path, f"""func part{number}(_ seed: Int) -> Int {{
    {result}
}}
""")
        sources.append(project.file(path, "sourcecode.swift"))
    resources = []
    if index % 10 == 0:
        resource = Path(name) / "Module.txt"
        write(root / resource, f"Fixture resource for {name}.\n")
        resources.append(project.file(resource, "text"))
    project.target(name, "framework", "framework", "wrapper.framework", sources=sources, resources=resources,
                   dependencies=deps, links=deps, DEFINES_MODULE="YES", SKIP_INSTALL="YES",
                   APPLICATION_EXTENSION_API_ONLY="YES", LD_RUNPATH_SEARCH_PATHS="$(inherited) @loader_path/..")


def add_extensions(root, project):
    extension_specs = {
        "ShareExtension": ("com.apple.share-services", "UIKit", "UIViewController",
                           {"NSExtensionActivationRule": {"NSExtensionActivationSupportsText": True}}),
        "NotificationExtension": ("com.apple.usernotifications.service", "UserNotifications",
                                  "UNNotificationServiceExtension", {}),
    }
    for name in EXTENSIONS:
        point, system_module, base, attributes = extension_specs[name]
        source = Path(name) / "Principal.swift"
        write(root / source, f"import {system_module}\n\nfinal class Principal: {base} {{}}\n")
        plist = Path(name) / "Info.plist"
        write_plist(root / plist, {"NSExtension": {
            "NSExtensionPointIdentifier": point, "NSExtensionPrincipalClass": "$(PRODUCT_MODULE_NAME).Principal",
            **({"NSExtensionAttributes": attributes} if attributes else {}),
        }})
        project.target(name, "app-extension", "appex", "wrapper.app-extension",
                       sources=[project.file(source, "sourcecode.swift")], INFOPLIST_FILE=str(plist),
                       APPLICATION_EXTENSION_API_ONLY="YES", SKIP_INSTALL="YES")


def add_prebuilts(root, project, count, path, env):
    slices = [(f"{platform.machine()}-apple-ios{SIMULATOR_MINIMUM}-simulator", "iphonesimulator", "iPhoneSimulator"),
              (f"arm64-apple-ios{SIMULATOR_MINIMUM}", "iphoneos", "iPhoneOS")]
    sdks = {sdk: subprocess.check_output(
        ["/usr/bin/xcrun", "--sdk", sdk, "--show-sdk-path"], text=True, env=env).strip() for _, sdk, _ in slices}
    swiftc = subprocess.check_output(["/usr/bin/xcrun", "--find", "swiftc"], text=True, env=env).strip()

    def build(item):
        index, name = item
        bundle = path / f"{name}.xcframework"
        with tempfile.TemporaryDirectory(prefix="benchmark-binary-") as directory:
            source = Path(directory) / "Value.swift"
            write(source, f"public func value() -> Int {{ {index + 1} }}\n")
            frameworks = []
            for target, sdk, sdk_name in slices:
                framework = Path(directory) / sdk / f"{name}.framework"
                module = framework / "Modules" / f"{name}.swiftmodule"
                module.mkdir(parents=True)
                module_platform = target.replace(SIMULATOR_MINIMUM, "")
                subprocess.run([
                    swiftc, "-target", target, "-sdk", sdks[sdk],
                    "-module-name", name, "-emit-library", "-o", framework / name,
                    "-emit-module", "-emit-module-path", module / f"{module_platform}.swiftmodule",
                    "-Xlinker", "-install_name", "-Xlinker", f"@rpath/{name}.framework/{name}", source,
                ], check=True, stdin=subprocess.DEVNULL, env=env)
                write_plist(framework / "Info.plist", {
                    "CFBundleExecutable": name, "CFBundleIdentifier": f"org.example.benchmark.{name}",
                    "CFBundleInfoDictionaryVersion": "6.0", "CFBundleName": name, "CFBundlePackageType": "FMWK",
                    "CFBundleShortVersionString": "1.0", "CFBundleVersion": "1",
                    "CFBundleSupportedPlatforms": [sdk_name], "MinimumOSVersion": SIMULATOR_MINIMUM,
                })
                frameworks.extend(["-framework", framework])
            subprocess.run(["/usr/bin/xcodebuild", "-create-xcframework", "-allow-internal-distribution",
                            *frameworks, "-output", root / bundle], check=True, stdin=subprocess.DEVNULL, env=env)
        return name, bundle

    with ThreadPoolExecutor(max_workers=min(4, count)) as workers:
        for name, bundle in workers.map(build, enumerate(prebuilt_names(count))):
            project.binaries[name] = project.file(bundle, "wrapper.xcframework",
                                                 source_tree="<absolute>" if bundle.is_absolute() else "<group>")


def add_objc_sources(root, project, count):
    sources = []
    for index, name in enumerate(objc_classes(count)):
        path = Path(APP) / f"{name}.m"
        steps = (5000 if index % 20 == 0 else 10000) if index % 10 == 0 else 1
        body = "".join(f"    value = (value * 31u) ^ {step + 1}u;\n" for step in range(steps))
        write(root / path, f"""#import <Foundation/Foundation.h>

@interface {name} : NSObject
@end

@implementation {name}
+ (unsigned)mix:(unsigned)value {{
{body}    return value;
}}
@end
""")
        sources.append(project.file(path, "sourcecode.c.objc"))
    return sources


def add_app(root, project, names, shapes):
    main = Path(APP) / "AppDelegate.swift"
    used = [names[0], *names[9::10], *project.binaries]
    imports = "\n".join(f"import {name}" for name in used)
    terms = ", ".join(f"{name}.value()" for name in used)
    write(root / main, f"""import UIKit
{imports}

@main
final class AppDelegate: UIResponder, UIApplicationDelegate {{
    var window: UIWindow?

    func application(_ application: UIApplication,
                     didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]?) -> Bool {{
        let controller = UIViewController()
        let label = UILabel(frame: UIScreen.main.bounds)
        let values = [{terms}]
        label.text = caption() + " \\(values.reduce(0, &+)) " + coreCaption()
        label.textAlignment = .center
        controller.view = label
        let window = UIWindow(frame: UIScreen.main.bounds)
        window.rootViewController = controller
        window.makeKeyAndVisible()
        self.window = window
        return true
    }}
}}
""")
    write(root / LEAF_EDIT, leaf_source(0))
    objc = Path(APP) / "Badge.m"
    library_import = "#include <compression.h>\n" if shapes.attached_library else ""
    library_method = ("""+ (size_t)scratchSize {
    return compression_encode_scratch_buffer_size(COMPRESSION_LZFSE);
}
""" if shapes.attached_library else "")
    write(root / objc, f"""#import <Foundation/Foundation.h>
{library_import}
@interface BenchmarkBadge : NSObject
@end

@implementation BenchmarkBadge
{library_method}@end
""")
    text = Path(APP) / "Fixture.txt"
    write(root / text, "Generated application resource.\n")
    assets = Path(APP) / "Assets.xcassets"
    info = {"author": "xcode", "version": 1}
    write(root / assets / "Contents.json", json.dumps({"info": info}) + "\n")
    write(root / assets / "Accent.colorset/Contents.json", json.dumps({"info": info, "colors": [{
        "idiom": "universal", "color": {"color-space": "srgb", "components": {
            "red": "0.10", "green": "0.30", "blue": "0.75", "alpha": "1.00",
        }},
    }]}) + "\n")
    sources = [project.file(path, kind) for path, kind in (
        (main, "sourcecode.swift"), (LEAF_EDIT, "sourcecode.swift"), (objc, "sourcecode.c.objc"),
    )]
    # Keep the header's module from autolinking the library even if the build drops the authored -l flag.
    source_flags = {sources[-1]: "-fno-autolink"} if shapes.attached_library else None
    sources.extend(add_objc_sources(root, project, shapes.objc_sources))
    products = [*names, *project.binaries]
    settings = {"OTHER_LDFLAGS": ["$(inherited)", f"-l{ATTACHED_LIBRARY}"]} if shapes.attached_library else {}
    project.target(APP, "application", "app", "wrapper.application",
                   sources=sources, resources=[project.file(text, "text"), project.file(assets, "folder.assetcatalog")],
                   dependencies=[*names, *EXTENSIONS], links=products, embedded_frameworks=products,
                   embedded_extensions=EXTENSIONS, LD_RUNPATH_SEARCH_PATHS="$(inherited) @executable_path/Frameworks",
                   source_flags=source_flags, **settings)


def add_tests(root, project):
    source = Path(TESTS) / "FixtureTests.swift"
    write(root / source, """import XCTest

final class FixtureTests: XCTestCase {
    func testFixtureNumber() {
        XCTAssertEqual((1...4).reduce(0, +), 10)
    }
}
""")
    project.target(TESTS, "bundle.unit-test", "xctest", "wrapper.cfbundle",
                   sources=[project.file(source, "sourcecode.swift")], SKIP_INSTALL="YES")


def create_parents(path, rollback):
    if path.is_dir():
        return
    create_parents(path.parent, rollback)
    try:
        path.mkdir()
    except FileExistsError:
        if not path.is_dir():
            raise
    else:
        rollback.callback(path.rmdir)


def generate(root, tier, shapes=Shapes(), *, env=None):
    with ExitStack() as rollback:
        create_parents(root.parent, rollback)
        root.mkdir()
        rollback.callback(shutil.rmtree, root)
        owners = {}
        projects = [Project(APP if index == 0 else f"LibraryProject{index:03d}", index, owners)
                    for index in range(shapes.projects)]
        app_project = projects[0]
        # Put the app project last in dependency order, so project references remain acyclic.
        framework_projects = [*projects[1:], app_project]
        names = modules(TIERS[tier])
        for index in range(len(names)):
            project = framework_projects[index * len(framework_projects) // len(names)]
            add_framework(root, project, names, index)
        add_extensions(root, app_project)
        if shapes.prebuilt_frameworks:
            resolved = root.resolve()
            path = resolved.with_name(f"{resolved.name}-prebuilts") if shapes.external_prebuilts else Path("Prebuilts")
            output = resolved / path
            output.mkdir()
            if shapes.external_prebuilts:
                rollback.callback(shutil.rmtree, output)
            add_prebuilts(resolved, app_project, shapes.prebuilt_frameworks, path, env)
        add_app(root, app_project, names, shapes)
        add_tests(root, app_project)
        for project in projects:
            project.save(root)
        app_project.save_workspace(root, projects)
        rollback.pop_all()


def main():
    parser = argparse.ArgumentParser(description="Generate an offline iOS benchmark workspace.")
    parser.add_argument("destination", type=Path, help="new directory for the generated workspace")
    parser.add_argument("--tier", choices=TIERS, default="large")
    add_shape_arguments(parser)
    args = parser.parse_args()
    generate(args.destination, args.tier, shape_arguments(parser, args))


if __name__ == "__main__":
    main()
