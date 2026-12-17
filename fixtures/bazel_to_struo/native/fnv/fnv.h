#ifndef WORDSTATS_FNV_H
#define WORDSTATS_FNV_H

#include <stddef.h>
#include <stdint.h>

uint64_t fnv1a_64(const uint8_t *data, size_t len);

#endif
