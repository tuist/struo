import XCTest
import Parity

@_silgen_name("archiveMarker") func marker() -> Int32
@_silgen_name("supportMarker") func supportMarker() -> Int32

final class Check: XCTestCase {
    func testFrameworkMarker() {
        XCTAssertEqual(bridge(), 42)
        XCTAssertEqual(marker(), 42)
        XCTAssertEqual(supportMarker(), 17)
    }
}
