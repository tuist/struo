#!/usr/bin/env python3
"""Generate the same native project for the small spec and the scaled benchmark."""

import argparse
import itertools
import json
import struct
import zlib
from pathlib import Path


class Project:
    def __init__(self, root):
        self.root = root
        self.keys = (f"{index:024X}" for index in itertools.count(1))
        self.objects = {}
        self.sources = []
        self.products = []
        products = self.obj("PBXGroup", name="Products", sourceTree="<group>", children=self.products)
        group = self.obj("PBXGroup", sourceTree="<group>", children=self.sources)
        self.sources.append(products)
        self.project = self.obj(
            "PBXProject", mainGroup=group, productRefGroup=products,
            buildConfigurationList=self.config(dict(
                ARCHS="arm64", SDKROOT="iphonesimulator", IPHONEOS_DEPLOYMENT_TARGET="17.0",
                SWIFT_VERSION="5.0", GENERATE_INFOPLIST_FILE="YES", CURRENT_PROJECT_VERSION="1",
                MARKETING_VERSION="1.0", TARGETED_DEVICE_FAMILY="1,2", ENABLE_DEBUG_DYLIB="NO",
                DEVELOPMENT_LANGUAGE="en", CODE_SIGN_IDENTITY="-", CODE_SIGNING_REQUIRED="NO",
            )),
            developmentRegion="en", knownRegions=["en", "fr", "de", "es"],
            compatibilityVersion="Xcode 14.0",
        )

    def obj(self, kind, **fields):
        key = next(self.keys)
        self.objects[key] = dict(isa=kind, **fields)
        return key

    def config(self, settings):
        debug = self.obj("XCBuildConfiguration", name="Debug", buildSettings=settings)
        return self.obj("XCConfigurationList", buildConfigurations=[debug], defaultConfigurationName="Debug")

    def source(self, path, text, file_type):
        source = self.root / path
        source.parent.mkdir(parents=True, exist_ok=True)
        source.write_text(text)
        return self.file(path, file_type)

    def file(self, path, file_type, *, product=False):
        entries = self.products if product else self.sources
        ref = self.obj(
            "PBXFileReference", path=path, sourceTree="BUILT_PRODUCTS_DIR" if product else "<group>",
            **{"explicitFileType" if product else "lastKnownFileType": file_type},
        )
        entries.append(ref)
        return ref

    def phase(self, kind, refs, *, attributes=(), **fields):
        files = [self.obj("PBXBuildFile", fileRef=ref, **(
            {"settings": {"ATTRIBUTES": list(attributes)}} if attributes else {}
        )) for ref in refs]
        return self.obj("PBX" + kind + "BuildPhase", buildActionMask="2147483647",
                        runOnlyForDeploymentPostprocessing="0", files=files, **fields)

    def dependency(self, target):
        proxy = self.obj("PBXContainerItemProxy", containerPortal=self.project, proxyType="1",
                         remoteGlobalIDString=target, remoteInfo=self.objects[target]["name"])
        return self.obj("PBXTargetDependency", target=target, targetProxy=proxy)

    def target(self, name, kind, product, phases, deps=(), **settings):
        return self.obj(
            "PBXNativeTarget", name=name, productName=name, productReference=product,
            productType="com.apple.product-type." + kind,
            buildConfigurationList=self.config(dict(settings, PRODUCT_NAME=name,
                                                     PRODUCT_BUNDLE_IDENTIFIER=f"com.example.demo.{name.lower()}")),
            buildPhases=phases, dependencies=[self.dependency(dep) for dep in deps],
        )

    def write(self, app, frameworks):
        self.objects[self.project]["targets"] = [app, *frameworks]
        project = self.root / "Demo.xcodeproj"
        schemes = project / "xcshareddata" / "xcschemes"
        schemes.mkdir(parents=True, exist_ok=True)
        (project / "project.pbxproj").write_text(
            "// !$*UTF8*$!\n{\narchiveVersion = 1;\nobjectVersion = 56;\nobjects = {\n"
            + "\n".join(f"{key} = {openstep(value)};" for key, value in self.objects.items())
            + f"\n}};\nrootObject = {self.project};\n}}\n"
        )
        (schemes / "App.xcscheme").write_text(f'''<?xml version="1.0" encoding="UTF-8"?>
<Scheme version="1.7">
 <BuildAction parallelizeBuildables="YES" buildImplicitDependencies="YES">
  <BuildActionEntries>
   <BuildActionEntry buildForTesting="YES" buildForRunning="YES" buildForProfiling="YES" buildForArchiving="YES" buildForAnalyzing="YES">
    <BuildableReference BuildableIdentifier="primary" BlueprintIdentifier="{app}" BuildableName="App.app" BlueprintName="App" ReferencedContainer="container:Demo.xcodeproj"/>
   </BuildActionEntry>
  </BuildActionEntries>
 </BuildAction>
 <LaunchAction buildConfiguration="Debug"/>
</Scheme>
''')


def openstep(value):
    if isinstance(value, dict):
        return "{" + " ".join(f"{key} = {openstep(item)};" for key, item in value.items()) + "}"
    if isinstance(value, list):
        return "(" + ", ".join(openstep(item) for item in value) + ")"
    return '"' + value.replace("\\", "\\\\").replace('"', '\\"') + '"'


def catalog(index):
    return json.dumps({
        "sourceLanguage": "en", "version": "1.0",
        "strings": {"fixture": {"localizations": {
            language: {"stringUnit": {"state": "translated", "value": f"{language}-{index}"}}
            for language in ("en", "fr", "de", "es")
        }}},
    })


def interface(storyboard):
    view = '<view id="8bC-Xf-vdC"><rect key="frame" x="0.0" y="0.0" width="320" height="480"/><autoresizingMask key="autoresizingMask" widthSizable="YES" heightSizable="YES"/></view>'
    if storyboard:
        view = view.replace("<view ", '<view key="view" ')
        body = f'''<scenes>
 <scene sceneID="tne-QT-ifu">
  <objects>
   <viewController id="BYZ-38-t0r" sceneMemberID="viewController">{view}</viewController>
   <placeholder placeholderIdentifier="IBFirstResponder" id="dkx-z0-nzr" sceneMemberID="firstResponder"/>
  </objects>
  <point key="canvasLocation" x="0" y="0"/>
 </scene>
</scenes>'''
        kind = 'Storyboard.XIB" initialViewController="BYZ-38-t0r'
    else:
        body = f"<objects>{view}</objects>"
        kind = "XIB"
    return f'''<?xml version="1.0" encoding="UTF-8"?>
<document type="com.apple.InterfaceBuilder3.CocoaTouch.{kind}" version="3.0" toolsVersion="24581" targetRuntime="iOS.CocoaTouch" useAutolayout="YES">
 <device id="retina6_12" orientation="portrait" appearance="light"/>
 <dependencies><deployment identifier="iOS"/><plugIn identifier="com.apple.InterfaceBuilder.IBCocoaTouchPlugin" version="24581"/></dependencies>
 {body}
</document>
'''


def png(size, color):
    def chunk(tag, data):
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data))
    return (b"\x89PNG\r\n\x1a\n"
            + chunk(b"IHDR", struct.pack(">2I5B", size, size, 8, 2, 0, 0, 0))
            + chunk(b"IDAT", zlib.compress((b"\0" + color * size) * size))
            + chunk(b"IEND", b""))


def generate(root, interfaces, catalogs, frameworks):
    project = Project(root)
    catalog_refs = [project.source(f"Strings/Table{i:03}.xcstrings", catalog(i), "text.json.xcstrings")
                    for i in range(catalogs)]
    framework_targets = []
    framework_products = []
    for i in range(frameworks):
        name = f"Kit{i:03}"
        source = project.source(f"Sources/{name}.swift", f"public func value() -> Int {{ {i} }}\n", "sourcecode.swift")
        product = project.file(name + ".framework", "wrapper.framework", product=True)
        phases = [project.phase("Sources", [source])]
        if i == 0:
            phases.append(project.phase("Resources", catalog_refs))
        framework_products.append(product)
        framework_targets.append(project.target(name, "framework", product, phases, DEFINES_MODULE="YES",
                                                DYLIB_INSTALL_NAME_BASE="@rpath", MACH_O_TYPE="mh_dylib"))

    art = []
    for i in range(interfaces):
        storyboard = i % 2 == 0
        suffix = "storyboard" if storyboard else "xib"
        art.append(project.source(f"Interfaces/Screen{i:03}.{suffix}", interface(storyboard), "file." + ("storyboard" if storyboard else "xib")))
    asset_file = root / "Assets.xcassets" / "Accent.colorset" / "Contents.json"
    asset_file.parent.mkdir(parents=True, exist_ok=True)
    asset_file.write_text(json.dumps({"colors": [{"idiom": "universal", "color": {"color-space": "srgb", "components": {
        "red": "1.000", "green": "0.000", "blue": "0.000", "alpha": "1.000",
    }}}], "info": {"author": "xcode", "version": 1}}))
    (asset_file.parent.parent / "Contents.json").write_text('{"info":{"author":"xcode","version":1}}')
    icon = root / "Assets.xcassets" / "AppIcon.appiconset"
    icon.mkdir(exist_ok=True)
    (icon / "Contents.json").write_text(json.dumps({
        "images": [{"filename": "Icon.png", "platform": "ios", "idiom": "universal", "size": "1024x1024"}],
        "info": {"author": "xcode", "version": 1},
    }))
    (icon / "Icon.png").write_bytes(png(1024, b"\x52\x98\xd0"))
    art.append(project.file("Assets.xcassets", "folder.assetcatalog"))
    app_source = project.source("Sources/main.swift", "import Kit000\nprint(value())\n", "sourcecode.swift")
    app_product = project.file("App.app", "wrapper.application", product=True)
    app = project.target("App", "application", app_product, [
        project.phase("Sources", [app_source]), project.phase("Frameworks", framework_products),
        project.phase("Resources", art), project.phase(
            "CopyFiles", framework_products, attributes=("CodeSignOnCopy", "RemoveHeadersOnCopy"),
            name="Embed Frameworks", dstSubfolderSpec="10", dstPath="",
        ),
    ], framework_targets, LD_RUNPATH_SEARCH_PATHS=["$(inherited)", "@executable_path/Frameworks"],
        ASSETCATALOG_COMPILER_APPICON_NAME="AppIcon",
        ASSETCATALOG_COMPILER_GENERATE_SWIFT_ASSET_SYMBOL_EXTENSIONS="NO")
    project.write(app, framework_targets)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    parser.add_argument("--interfaces", type=int, default=4)
    parser.add_argument("--catalogs", type=int, default=3)
    parser.add_argument("--frameworks", type=int, default=3)
    args = parser.parse_args()
    generate(args.root, args.interfaces, args.catalogs, args.frameworks)
