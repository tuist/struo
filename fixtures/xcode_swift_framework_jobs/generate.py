#!/usr/bin/env python3
"""Generate Xcode projects for the Swift framework jobs spec and benchmark."""

import argparse
from pathlib import Path
from string import Template


MODEL = Template('''import Foundation

public struct Model$index: Codable, Hashable {
    public struct Row: Codable, Hashable {
        public var key: String
        public var amount: Int
        public var enabled: Bool
    }

    public enum SortOrder: String, Codable, Hashable {
        case byKey
        case byAmount
    }

    public let rows: [Row]

    public init(seed: Int) {
        rows = (0..<8).map { offset in
            Row(key: "row-\\(offset)", amount: seed + offset, enabled: offset % 2 == 0)
        }
    }

    public static let weight = $weight
    public static func adjacentWeight() -> Int {
        Model$previous.weight + Model$following.weight
    }

    public func selected(in order: SortOrder) -> [Row] {
        rows.filter(\\.enabled).sorted { lhs, rhs in
            switch order {
            case .byKey: return lhs.key < rhs.key
            case .byAmount: return lhs.amount < rhs.amount
            }
        }
    }

    public func summary(in order: SortOrder) -> [String: Int] {
        Dictionary(uniqueKeysWithValues: selected(in: order).map { ($$0.key, $$0.amount) })
    }

    public func json() throws -> Data {
        try JSONEncoder().encode(self)
    }
}
''')


def entries(*ids):
    return '(' + ', '.join(ids) + ')'


def generate(root, modules, platform, *, detailed=False, catalog_jobs=None, chain=False):
    project = root / 'Sample.xcodeproj'
    project.mkdir(parents=True)
    objects = []

    details = Template(Path(__file__).with_name('Details.swift.in').read_text()) if detailed else None

    def obj(kind, **values):
        key = f'{len(objects) + 1:024X}'
        fields = ' '.join(f'{name} = {value};' for name, value in values.items())
        objects.append(f'  {key} = {{isa = {kind}; {fields}}};')
        return key

    def config(**values):
        settings = ' '.join(f'{name} = {value};' for name, value in values.items())
        debug = obj('XCBuildConfiguration', name='Debug', buildSettings='{ ' + settings + ' }')
        return obj('XCConfigurationList', buildConfigurations=entries(debug), defaultConfigurationName='Debug')

    def file_ref(path, type_key, file_type, source_tree='"<group>"'):
        return obj('PBXFileReference', path=path, sourceTree=source_tree, **{type_key: file_type})

    source_refs = []
    product_refs = []

    def target(name, sources, dependencies=(), *, app=False):
        files = [file_ref(src, 'lastKnownFileType', 'sourcecode.swift') for src in sources]
        source_refs.extend(files)
        sources_phase = obj('PBXSourcesBuildPhase', files=entries(*[
            obj('PBXBuildFile', fileRef=ref) for ref in files
        ]))
        phases = [sources_phase]
        dependency_refs = []
        settings = {'PRODUCT_NAME': name}
        if app:
            if platform == 'ios':
                product_type, file_type, suffix = 'application', 'wrapper.application', '.app'
            else:
                product_type, file_type, suffix = 'tool', '"compiled.mach-o.executable"', ''
        if dependencies:
            phases.append(obj('PBXFrameworksBuildPhase', files=entries(*[
                obj('PBXBuildFile', fileRef=ref) for _, ref in dependencies
            ])))
            dependency_refs = [obj('PBXTargetDependency', target=dep) for dep, _ in dependencies]
        if app:
            if platform == 'ios':
                phases.append(obj('PBXCopyFilesBuildPhase', dstPath='""', dstSubfolderSpec=10, name='"Embed Frameworks"', files=entries(*[
                    obj('PBXBuildFile', fileRef=ref, settings='{ATTRIBUTES = (RemoveHeadersOnCopy);}')
                    for _, ref in dependencies
                ])))
            settings['LD_RUNPATH_SEARCH_PATHS'] = '"@executable_path/Frameworks @executable_path"'
        else:
            product_type, file_type, suffix = 'framework', 'wrapper.framework', '.framework'
            settings['DEFINES_MODULE'] = 'YES'
            if platform == 'ios':
                settings['LD_DYLIB_INSTALL_NAME'] = f'"@rpath/{name}.framework/{name}"'
            if name == 'Catalog' and catalog_jobs is not None:
                settings['OTHER_SWIFT_FLAGS'] = f'"-j{catalog_jobs}"'
        product = file_ref(name + suffix, 'explicitFileType', file_type, 'BUILT_PRODUCTS_DIR')
        product_refs.append(product)
        target_id = obj('PBXNativeTarget', name=name, productName=name, productReference=product,
                        productType=f'"com.apple.product-type.{product_type}"',
                        buildConfigurationList=config(PRODUCT_BUNDLE_IDENTIFIER=f'com.example.{name}', **settings),
                        buildPhases=entries(*phases), dependencies=entries(*dependency_refs))
        return target_id, product

    dependencies = []
    previous_module = None
    for module, count in modules.items():
        (root / module).mkdir()
        swift_paths = []
        for index in range(count):
            swift_path = f'{module}/Model{index:04}.swift'
            previous = (index - 1) % count
            following = (index + 1) % count
            source = MODEL.substitute(index=index, previous=previous, following=following, weight=index + 1)
            if details is not None:
                source += details.substitute(index=index, previous=previous)
            if chain and previous_module is not None and index == 0:
                source = f'import {previous_module}\n' + source
                source += f'\npublic func predecessorWeight() -> Int {{ {previous_module}.Model0.adjacentWeight() }}\n'
            (root / swift_path).write_text(source)
            swift_paths.append(swift_path)
        dependencies.append(target(module, swift_paths, dependencies[-1:] if chain else ()))
        previous_module = module

    imports = '\n'.join(f'import {module}' for module in modules)
    calls = ' + '.join(f'{module}.Model0.adjacentWeight()' for module in modules)
    if chain and not detailed:
        calls += f' + {previous_module}.predecessorWeight()'
    (root / 'main.swift').write_text(f'{imports}\n\nprint({calls})\n')
    app, _ = target('Sample', ['main.swift'], dependencies, app=True)
    products_group = obj('PBXGroup', name='Products', sourceTree='"<group>"', children=entries(*product_refs))
    main_group = obj('PBXGroup', sourceTree='"<group>"', children=entries(*source_refs, products_group))
    sdk, deployment = ('iphoneos', 'IPHONEOS_DEPLOYMENT_TARGET') if platform == 'ios' else ('macosx', 'MACOSX_DEPLOYMENT_TARGET')
    arch = {'ARCHS': 'arm64'} if platform == 'ios' else {}
    project_config = config(SDKROOT=sdk, **{deployment: '17.0' if platform == 'ios' else '13.0'}, **arch,
                            SWIFT_VERSION='5.0', SWIFT_OPTIMIZATION_LEVEL='"-Onone"',
                            SWIFT_COMPILATION_MODE='singlefile', SWIFT_ENABLE_BATCH_MODE='YES',
                            DEBUG_INFORMATION_FORMAT='dwarf', CODE_SIGNING_ALLOWED='NO',
                            GENERATE_INFOPLIST_FILE='YES', COMPILATION_CACHE_ENABLE_CACHING='NO',
                            SWIFT_EMIT_LOC_STRINGS='NO', ENABLE_DEBUG_DYLIB='NO')
    project_id = obj('PBXProject', mainGroup=main_group, productRefGroup=products_group,
                     buildConfigurationList=project_config, compatibilityVersion='"Xcode 14.0"',
                     targets=entries(app, *(dep for dep, _ in dependencies)))
    (project / 'project.pbxproj').write_text(
        '// !$*UTF8*$!\n{\n archiveVersion = 1;\n objectVersion = 56;\n objects = {\n' +
        '\n'.join(objects) + '\n };\n rootObject = ' + project_id + ';\n}\n')
    schemes = project / 'xcshareddata' / 'xcschemes'
    schemes.mkdir(parents=True)
    app_product = 'Sample.app' if platform == 'ios' else 'Sample'
    (schemes / 'Sample.xcscheme').write_text(f'''<?xml version="1.0" encoding="UTF-8"?>
<Scheme version="1.7">
   <BuildAction parallelizeBuildables="YES" buildImplicitDependencies="YES">
      <BuildActionEntries>
         <BuildActionEntry buildForRunning="YES">
            <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{app}"
               BuildableName="{app_product}" BlueprintName="Sample" ReferencedContainer="container:Sample.xcodeproj"/>
         </BuildActionEntry>
      </BuildActionEntries>
   </BuildAction>
   <LaunchAction buildConfiguration="Debug"/>
</Scheme>
''')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('destination', type=Path)
    parser.add_argument('shape', choices=['spec', 'chain-spec', 'large', 'small', 'chain'])
    parser.add_argument('--platform', choices=['macos', 'ios'], default='ios')
    parser.add_argument('--catalog-jobs', type=int)
    args = parser.parse_args()
    modules = {
        'spec': {'Catalog': 33, 'Metrics': 2},
        'chain-spec': {'Catalog': 33, 'Metrics': 26},
        'large': {'Catalog': 1700},
        'small': {f'Module{index:02}': 16 for index in range(24)},
        'chain': {f'Layer{index:02}': 150 for index in range(5)},
    }[args.shape]
    generate(args.destination, modules, args.platform, detailed=args.shape not in ['spec', 'chain-spec'],
             catalog_jobs=args.catalog_jobs, chain=args.shape in ['chain', 'chain-spec'])


if __name__ == '__main__':
    main()
