import Darwin
import Foundation

let path = CommandLine.arguments[1]
if dlopen(path, RTLD_NOW) == nil {
    fatalError(String(cString: dlerror()))
}
print(NSClassFromString("TwinMarker") == nil ? "TwinMarker missing" : "TwinMarker found")
