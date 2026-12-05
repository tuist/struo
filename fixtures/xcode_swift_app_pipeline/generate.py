#!/usr/bin/env python3
"""Generate a mixed Swift/Objective-C iOS Simulator app for specs or benchmarks."""

import argparse
import plistlib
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


def write_project(project, sources, mixed, whole_module, objcxx, has_response):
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

    def app_target(name, app_refs, link_settings, **settings):
        source_phase = obj('PBXSourcesBuildPhase', buildActionMask=2147483647, runOnlyForDeploymentPostprocessing=0,
                           files=entries(*(obj('PBXBuildFile', fileRef=ref) for ref in app_refs)))
        product = obj('PBXFileReference', path=f'{name}.app', explicitFileType='wrapper.application',
                      sourceTree='BUILT_PRODUCTS_DIR')
        target_config = config(
            PRODUCT_NAME=name, PRODUCT_MODULE_NAME='Sample', TARGETED_DEVICE_FAMILY=1,
            PRODUCT_BUNDLE_IDENTIFIER=f'com.example.{name.lower()}',
            CURRENT_PROJECT_VERSION=1, MARKETING_VERSION='1.0',
            INFOPLIST_FILE='Info.plist' if name == 'Sample' else 'Control.plist',
            **({'SWIFT_OBJC_BRIDGING_HEADER': 'Sources/Bridge.h',
                'SWIFT_OBJC_INTERFACE_HEADER_NAME': '"Sample-Swift.h"'} if mixed else {}),
            **settings, OTHER_LDFLAGS=link_settings, DEAD_CODE_STRIPPING='YES')
        app = obj('PBXNativeTarget', name=name, productName=name, productReference=product,
                  productType='"com.apple.product-type.application"', buildRules=entries(), dependencies=entries(),
                  buildConfigurationList=target_config, buildPhases=entries(source_phase))
        return app, product

    link_settings = ['"$(inherited)"']
    if has_response:
        link_settings.append('"@$(SRCROOT)/Linker.rsp"')
    swift_settings = {}
    if objcxx:
        link_settings.append('"-lc++"')
        swift_settings['SWIFT_ACTIVE_COMPILATION_CONDITIONS'] = 'WITH_OBJCXX'
    elif not mixed and not whole_module:
        swift_settings['OTHER_SWIFT_FLAGS'] = '("-wmo", "-no-whole-module-optimization")'
    app, product = app_target('Sample', refs, entries(*link_settings), **swift_settings)
    apps, product_refs = [('Sample', app)], [product]
    if objcxx:
        control, control_product = app_target('Control', refs[:-1], '("$(inherited)")')
        apps.append(('Control', control))
        product_refs.append(control_product)
    auxiliary_refs = [file_ref('Info.plist', 'text.plist.xml')]
    if mixed:
        auxiliary_refs.append(file_ref('Sources/Bridge.h', 'sourcecode.c.h'))
    if objcxx:
        auxiliary_refs.append(file_ref('Control.plist', 'text.plist.xml'))
    if has_response:
        auxiliary_refs.append(file_ref('Linker.rsp', 'text'))
    products = obj('PBXGroup', name='Products', sourceTree='"<group>"', children=entries(*product_refs))
    main_group = obj('PBXGroup', sourceTree='"<group>"', children=entries(*refs, *auxiliary_refs, products))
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
                     projectRoot='""', targets=entries(*(target for _, target in apps)))
    schemes = project / 'xcshareddata' / 'xcschemes'
    schemes.mkdir(parents=True)
    (project / 'project.pbxproj').write_text(
        '// !$*UTF8*$!\n{\n archiveVersion = 1;\n objectVersion = 56;\n objects = {\n' +
        '\n'.join(objects) + '\n };\n rootObject = ' + project_id + ';\n}\n', encoding='utf-8')
    for name, target in apps:
        buildable = f'''<BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{target}"
                   BuildableName="{name}.app" BlueprintName="{name}" ReferencedContainer="container:Sample.xcodeproj"/>'''
        (schemes / f'{name}.xcscheme').write_text(f'''<?xml version="1.0" encoding="UTF-8"?>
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


def generate(root, swift_count, objc_count, whole_module, objcxx, linker_response):
    source_dir = root / 'Sources'
    source_dir.mkdir(parents=True)
    sources = []

    def source(name, contents, file_type):
        (source_dir / name).write_text(contents, encoding='utf-8')
        sources.append((f'Sources/{name}', file_type))

    score = 'Tile0000.score(7)'
    if objc_count:
        score = f'sample_objc_roundtrip({score})'
    app = APP.replace('$score', score)
    if objcxx:
        app = APP.replace('let score = $score', rf'''#if WITH_OBJCXX
        let score = sample_objcxx_value({score})
        #else
        let score = {score}
        #endif
        FileHandle.standardOutput.write(Data("Sample score: \(score)\n".utf8))''')
    source('App.swift', app, 'sourcecode.swift')
    for index in range(swift_count - 1):
        source(f'Tile{index:04}.swift', tile(index, swift_count - 1), 'sourcecode.swift')
    for index in range(objc_count):
        source(f'Step{index:04}.m', objc_step(index, objc_count), 'sourcecode.c.objc')
    if objc_count:
        bridge = 'int sample_objc_roundtrip(int input);\n'
        if objcxx:
            bridge += 'int sample_objcxx_value(int input);\n'
        (source_dir / 'Bridge.h').write_text(bridge, encoding='utf-8')
    if objcxx:
        source('StepCxx.mm', '''#include <string>

extern "C" int sample_objcxx_value(int input) {
    return static_cast<int>(std::to_string(input).size());
}
''', 'sourcecode.cpp.objcpp')
    if linker_response is None and not objcxx:
        linker_response = ('-Xlinker -u -Xlinker _sample_response_marker_a' if objc_count
                           else '-Xlinker -rpath -Xlinker @loader_path/Before')
    if linker_response is not None:
        (root / 'Linker.rsp').write_text(linker_response + '\n', encoding='utf-8')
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
    if objcxx:
        control_plist = plistlib.loads((root / 'Info.plist').read_bytes())
        control_plist.update(CFBundleExecutable='Control', CFBundleIdentifier='com.example.control',
                             CFBundleName='Control')
        (root / 'Control.plist').write_bytes(plistlib.dumps(control_plist))
    write_project(root / 'Sample.xcodeproj', sources, bool(objc_count), whole_module, objcxx, linker_response is not None)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination', type=Path)
    parser.add_argument('--small', action='store_true', help='generate a compact project for integration tests')
    parser.add_argument('--swift-only', action='store_true', help='omit Objective-C sources and bridging header')
    parser.add_argument('--whole-module', action='store_true', help='compile Swift in whole-module mode')
    parser.add_argument('--objcxx', action='store_true', help='add one Objective-C++ file and a control target without it')
    parser.add_argument('--linker-response', help='set the contents of the app linker response file')
    args = parser.parse_args()
    if args.objcxx and (args.swift_only or args.whole_module):
        parser.error('--objcxx requires a mixed batch-mode project')
    swift_count, objc_count = (40, 10) if args.small else (2000, 300)
    generate(args.destination, swift_count, 0 if args.swift_only else objc_count, args.whole_module,
             args.objcxx, args.linker_response)


if __name__ == '__main__':
    main()
