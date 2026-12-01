@freestanding(expression)
macro answer() -> Int = #externalMacro(module: "DemoMacros", type: "Answer")

@main
struct Client {
    static func main() {
        print(#answer())
    }
}
