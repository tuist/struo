import Bridge
import Foundation
import Payload

@main
struct App {
    static func main() {
        print(bridgeValue() + Int(PayloadTag))
    }
}
