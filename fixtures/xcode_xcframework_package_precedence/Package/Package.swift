// swift-tools-version: 5.9
import PackageDescription

let module = "Shared"
let package = Package(
    name: "SourcePackage",
    products: [.library(name: module, targets: [module])],
    targets: [.target(name: module, path: "Sources")]
)
