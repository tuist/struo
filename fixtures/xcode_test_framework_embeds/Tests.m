#import <XCTest/XCTest.h>

extern int shared_value(void);

@interface AppTests : XCTestCase
@end

@implementation AppTests
- (void)testSharedValue { XCTAssertEqual(shared_value(), 1); }
@end
