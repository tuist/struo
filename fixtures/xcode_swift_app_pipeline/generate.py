#!/usr/bin/env python3
"""Generate a mixed Swift/Objective-C iOS Simulator app for specs or benchmarks."""

import argparse
import plistlib
import shutil
from pathlib import Path


APP = '''import UIKit

@objc(SampleSwiftAPI)
public final class SampleSwiftAPI: NSObject {
    @objc(adjustedValue:)
    public static func adjustedValue(_ value: Int32) -> Int32 {
        return (value &+ Tile0000.seed(2)) & 0x7fff
    }
}

@main
final class SampleAppDelegate: UIResponder, UIApplicationDelegate {}

@objc(SampleSceneDelegate)
final class SampleSceneDelegate: UIResponder, UIWindowSceneDelegate {
    var window: UIWindow?

    func scene(_ scene: UIScene, willConnectTo session: UISceneSession,
               options connectionOptions: UIScene.ConnectionOptions) {
        guard let scene = scene as? UIWindowScene else { return }
        let score = $score
        let label = UILabel()
        label.text = "Sample score: \\(score)"
        label.textAlignment = .center
        label.backgroundColor = .systemBackground
        let controller = UIViewController()
        controller.view = label
        let window = UIWindow(windowScene: scene)
        window.rootViewController = controller
        window.makeKeyAndVisible()
        self.window = window
    }
}
'''

def tile(index, count):
    previous = (index - 1) % count
    neighbor = (index + 17) % count
    lanes = ''.join(f'''    static func lane{lane}(_ value: Int32) -> Int32 {{
        let local = seed(value)
        let adjacent = Tile{neighbor:04}.seed(local)
        let offset = Tile{previous:04}.seed(value)
        var score = local &* {lane + 3}
        if adjacent.isMultiple(of: 2) {{
            score = score &+ offset
        }} else {{
            score = score &- offset
        }}
        let limit: Int32 = 0x7fff
        let normalized = score & limit
        return normalized &+ (adjacent & 0x0f)
    }}

''' for lane in range(8))
    return f'''enum Tile{index:04} {{
    static func seed(_ value: Int32) -> Int32 {{
        return value &+ {index + 1}
    }}

{lanes}    static func score(_ value: Int32) -> Int32 {{
        let leading = lane0(value) &+ lane1(value) &+ lane2(value) &+ lane3(value)
        let trailing = lane4(value) &+ lane5(value) &+ lane6(value) &+ lane7(value)
        return leading &+ trailing
    }}
}}
'''


def objc_step(index, count):
    name = f'sample_objc_step_{index:04}' if index else 'sample_objc_roundtrip'
    next_step = f'sample_objc_step_{index + 1:04}'
    declaration = f'int {next_step}(int input);\n\n' if index + 1 < count else ''
    result = f'{next_step}(adjusted)' if declaration else 'adjusted'
    markers = '''
// Only the symbol named in Linker.rsp should survive dead stripping.
int sample_response_marker_a(void) { return 11; }
int sample_response_marker_b(void) { return 29; }
''' if index == 0 else ''
    return f'''#import <Foundation/Foundation.h>
#import "Sample-Swift.h"
#import "Bridge.h"

{declaration}int {name}(int input) {{
    int adjusted = [SampleSwiftAPI adjustedValue:input + {index}];
    return {result};
}}
{markers}'''


def entries(*ids):
    return '(' + ', '.join(ids) + ')'


def write_project(project, sources, mixed, whole_module, resources, instrumentation):
    objects = []

    def obj(kind, **values):
        key = f'{len(objects) + 1:024X}'
        fields = ' '.join(f'{name} = {value};' for name, value in values.items())
        objects.append(f'  {key} = {{isa = {kind}; {fields}}};')
        return key

    def config(**values):
        settings = ' '.join(f'{name} = {value};' for name, value in values.items())
        debug = obj('XCBuildConfiguration', name='Debug', buildSettings='{ ' + settings + ' }')
        return obj('XCConfigurationList', buildConfigurations=entries(debug), defaultConfigurationName='Debug')

    def file_ref(path, file_type):
        return obj('PBXFileReference', path=path, lastKnownFileType=file_type, sourceTree='"<group>"')

    refs = [file_ref(path, file_type) for path, file_type in sources]
    source_phase = obj('PBXSourcesBuildPhase', buildActionMask=2147483647, runOnlyForDeploymentPostprocessing=0,
                       files=entries(*(obj('PBXBuildFile', fileRef=ref) for ref in refs)))
    resource_refs = [file_ref(path, file_type) for path, file_type in resources]
    phases = [source_phase]
    if resource_refs:
        phases.append(obj('PBXResourcesBuildPhase', buildActionMask=2147483647,
                          runOnlyForDeploymentPostprocessing=0,
                          files=entries(*(obj('PBXBuildFile', fileRef=ref) for ref in resource_refs))))
    product = obj('PBXFileReference', path='Sample.app', explicitFileType='wrapper.application',
                  sourceTree='BUILT_PRODUCTS_DIR')
    products = obj('PBXGroup', name='Products', sourceTree='"<group>"', children=entries(product))
    main_group = obj('PBXGroup', sourceTree='"<group>"', children=entries(
        *refs, *resource_refs, *([file_ref('Sources/Bridge.h', 'sourcecode.c.h')] if mixed else []),
        file_ref('Info.plist', 'text.plist.xml'), file_ref('Linker.rsp', 'text'), products))
    target_config = config(
        **({'OTHER_CFLAGS': {
            'coverage': '("$(inherited)", "-fprofile-instr-generate", "-fcoverage-mapping")',
            'sanitizer': '("$(inherited)", "-fsanitize=address")',
        }[instrumentation]} if instrumentation else {}),
        PRODUCT_NAME='Sample', PRODUCT_MODULE_NAME='Sample', PRODUCT_BUNDLE_IDENTIFIER='com.example.sample',
        CURRENT_PROJECT_VERSION=1, MARKETING_VERSION='1.0', INFOPLIST_FILE='Info.plist',
        TARGETED_DEVICE_FAMILY=1,
        **({'SWIFT_OBJC_BRIDGING_HEADER': 'Sources/Bridge.h',
            'SWIFT_OBJC_INTERFACE_HEADER_NAME': '"Sample-Swift.h"'} if mixed else {}),
        # Also exercise a later driver argument cancelling an authored WMO flag.
        **({'OTHER_SWIFT_FLAGS': '("-wmo", "-no-whole-module-optimization")'} if not mixed and not whole_module else {}),
        OTHER_LDFLAGS='("$(inherited)", "@$(SRCROOT)/Linker.rsp")', DEAD_CODE_STRIPPING='YES')
    app = obj('PBXNativeTarget', name='Sample', productName='Sample', productReference=product,
              productType='"com.apple.product-type.application"', buildRules=entries(), dependencies=entries(),
              buildConfigurationList=target_config, buildPhases=entries(*phases))
    project_config = config(
        SDKROOT='iphonesimulator', SUPPORTED_PLATFORMS='iphonesimulator', IPHONEOS_DEPLOYMENT_TARGET='17.0',
        ARCHS='arm64', SWIFT_VERSION='5.0', SWIFT_OPTIMIZATION_LEVEL='"-Onone"',
        SWIFT_COMPILATION_MODE='wholemodule' if whole_module else 'singlefile',
        SWIFT_ENABLE_BATCH_MODE='YES', CLANG_ENABLE_MODULES='YES', CLANG_ENABLE_OBJC_ARC='YES',
        DEBUG_INFORMATION_FORMAT='dwarf', CODE_SIGN_IDENTITY='"-"', ENABLE_DEBUG_DYLIB='NO',
        COMPILATION_CACHE_ENABLE_CACHING='NO', SWIFT_EMIT_LOC_STRINGS='NO')
    project_id = obj('PBXProject', mainGroup=main_group, productRefGroup=products,
                     buildConfigurationList=project_config, compatibilityVersion='"Xcode 14.0"',
                     developmentRegion='en', knownRegions=entries('en', 'Base'), projectDirPath='""',
                     projectRoot='""', targets=entries(app))
    schemes = project / 'xcshareddata' / 'xcschemes'
    schemes.mkdir(parents=True)
    (project / 'project.pbxproj').write_text(
        '// !$*UTF8*$!\n{\n archiveVersion = 1;\n objectVersion = 56;\n objects = {\n' +
        '\n'.join(objects) + '\n };\n rootObject = ' + project_id + ';\n}\n', encoding='utf-8')
    buildable = f'''<BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{app}"
               BuildableName="Sample.app" BlueprintName="Sample" ReferencedContainer="container:Sample.xcodeproj"/>'''
    (schemes / 'Sample.xcscheme').write_text(f'''<?xml version="1.0" encoding="UTF-8"?>
<Scheme version="1.7">
   <BuildAction parallelizeBuildables="YES" buildImplicitDependencies="YES">
      <BuildActionEntries>
         <BuildActionEntry buildForRunning="YES">
            {buildable}
         </BuildActionEntry>
      </BuildActionEntries>
   </BuildAction>
   <LaunchAction buildConfiguration="Debug">
      <BuildableProductRunnable runnableDebuggingMode="0">
         {buildable}
      </BuildableProductRunnable>
   </LaunchAction>
</Scheme>
''', encoding='utf-8')


def generate(root, swift_count, objc_count, whole_module, resources=False, instrumentation=None):
    source_dir = root / 'Sources'
    source_dir.mkdir(parents=True)
    sources = []

    def source(name, contents, file_type):
        (source_dir / name).write_text(contents, encoding='utf-8')
        sources.append((f'Sources/{name}', file_type))

    score = 'Tile0000.score(7)'
    if objc_count:
        score = f'sample_objc_roundtrip({score})'
    source('App.swift', APP.replace('$score', score), 'sourcecode.swift')
    for index in range(swift_count - 1):
        source(f'Tile{index:04}.swift', tile(index, swift_count - 1), 'sourcecode.swift')
    for index in range(objc_count):
        source(f'Step{index:04}.m', objc_step(index, objc_count), 'sourcecode.c.objc')
    if objc_count:
        (source_dir / 'Bridge.h').write_text('int sample_objc_roundtrip(int input);\n', encoding='utf-8')
    if objc_count:
        linker_flags = '-Xlinker -u -Xlinker _sample_response_marker_a'
    else:
        linker_flags = '-Xlinker -rpath -Xlinker @loader_path/Before'
    (root / 'Linker.rsp').write_text(linker_flags + '\n', encoding='utf-8')
    if instrumentation == 'coverage':
        with (root / 'Linker.rsp').open('a', encoding='utf-8') as response:
            response.write('-profile-generate -profile-coverage-mapping\n')
    elif instrumentation == 'sanitizer':
        with (root / 'Linker.rsp').open('a', encoding='utf-8') as response:
            response.write('-sanitize=address -Xlinker -u -Xlinker _sample_swift_read\n')
            response.write('-Xlinker -u -Xlinker _sample_objc_read\n')
        with (source_dir / 'App.swift').open('a', encoding='utf-8') as source:
            source.write('\n@_cdecl("sample_swift_read")\n'
                         'public func sampleSwiftRead(_ pointer: UnsafePointer<Int32>) -> Int32 { pointer.pointee }\n')
        with (source_dir / 'Step0000.m').open('a', encoding='utf-8') as source:
            source.write('\nint sample_objc_read(const int *pointer) { return *pointer; }\n')
    resource_entries = []
    if resources:
        resource_entries = [('Greeting.txt', 'text'), ('Panel.xib', 'file.xib')]
        for path, _ in resource_entries:
            shutil.copyfile(Path(__file__).with_name(path), root / path)
    with (root / 'Info.plist').open('wb') as plist:
        plistlib.dump({
            'CFBundleDevelopmentRegion': 'en',
            'CFBundleExecutable': 'Sample',
            'CFBundleIdentifier': 'com.example.sample',
            'CFBundleInfoDictionaryVersion': '6.0',
            'CFBundleName': 'Sample',
            'CFBundlePackageType': 'APPL',
            'CFBundleShortVersionString': '1.0',
            'CFBundleVersion': '1',
            'UIApplicationSceneManifest': {
                'UIApplicationSupportsMultipleScenes': False,
                'UISceneConfigurations': {'UIWindowSceneSessionRoleApplication': [
                    {'UISceneConfigurationName': 'Default', 'UISceneDelegateClassName': 'SampleSceneDelegate'},
                ]},
            },
            'UILaunchScreen': {},
        }, plist)
    write_project(root / 'Sample.xcodeproj', sources, bool(objc_count), whole_module,
                  resource_entries, instrumentation)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination', type=Path)
    parser.add_argument('--small', action='store_true', help='generate 33 Swift and 4 Objective-C files')
    parser.add_argument('--swift-only', action='store_true', help='omit Objective-C sources and bridging header')
    parser.add_argument('--whole-module', action='store_true', help='compile Swift in whole-module mode')
    parser.add_argument('--resources', action='store_true', help='include a XIB and a text resource')
    parser.add_argument('--instrumentation', choices=['coverage', 'sanitizer'],
                        help='instrument both Swift and Objective-C')
    parser.add_argument('--swift-count', type=int, help='override the number of Swift sources')
    parser.add_argument('--objc-count', type=int, help='override the number of Objective-C sources')
    args = parser.parse_args()
    swift_count, objc_count = (33, 4) if args.small else (2000, 300)
    if args.swift_count is not None:
        if args.swift_count < 2:
            parser.error('--swift-count must be at least 2')
        swift_count = args.swift_count
    if args.objc_count is not None:
        if args.objc_count < 0:
            parser.error('--objc-count must be nonnegative')
        objc_count = args.objc_count
    if args.instrumentation and (args.swift_only or not objc_count):
        parser.error('--instrumentation requires the mixed-language app')
    generate(args.destination, swift_count, 0 if args.swift_only else objc_count,
             args.whole_module, args.resources, args.instrumentation)


if __name__ == '__main__':
    main()
