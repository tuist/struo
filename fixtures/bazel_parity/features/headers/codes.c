#include "internal.h"
#include "codes/codes.h"

int version(void);

int codes(void) { return version() * INTERNAL_FACTOR; }
