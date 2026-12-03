#import <Foundation/Foundation.h>
#include "Payload.h"

@interface PayloadMarker : NSObject
@end
@implementation PayloadMarker
@end

int payloadValue(void) {
    return [PayloadMarker class] ? 35 : 0;
}
