import Foundation

@main
struct Plugin {
    static func main() throws {
        // Speak just the two Swift compiler plug-in messages this fixture needs,
        // without downloading SwiftSyntax or relying on Xcode's private SPI.
        let input = FileHandle.standardInput
        let output = FileHandle.standardOutput
        while let header = try input.read(upToCount: 8), header.count == 8 {
            let count = header.withUnsafeBytes { $0.loadUnaligned(as: UInt64.self).littleEndian }
            let data = input.readData(ofLength: Int(count))
            let request = try JSONSerialization.jsonObject(with: data) as! [String: Any]
            let response: String
            if request["getCapability"] != nil {
                response = #"{"getCapabilityResult":{"capability":{"protocolVersion":4}}}"#
            } else {
                let expansion = request["expandFreestandingMacro"] as! [String: Any]
                let macro = expansion["macro"] as! [String: String]
                precondition(macro["moduleName"] == "DemoMacros" && macro["typeName"] == "Answer")
                response = #"{"expandFreestandingMacroResult":{"expandedSource":"42","diagnostics":[]}}"#
            }
            var size = UInt64(response.utf8.count).littleEndian
            output.write(withUnsafeBytes(of: &size) { Data($0) })
            output.write(Data(response.utf8))
        }
    }
}
