#include "math.h"

uint64_t mix_value(uint64_t x) {
    return (x * 6364136223846793005ULL + 1442695040888963407ULL) ^ (x >> 17);
}

uint64_t double_mix(uint64_t x) {
    return mix_value(x) ^ mix_value(x + 1);
}
