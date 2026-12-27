/* A test signal in which every stereo frame says where it comes from.
 *
 * 48 bits per frame: track (8), index (28), check (12), scrambled so that all
 * 24 bits of both channels move. Any changed bit, lost, repeated or misplaced
 * frame is therefore visible in the output alone. signal_check.py decodes it. */
#include <stdint.h>

#define M48 0xffffffffffffull

static inline uint64_t signal_word(uint32_t track, uint64_t index) {
    uint64_t check = (index * 2654435761u + track * 40503u + 0xabc) >> 7 & 0xfff;
    uint64_t w = (uint64_t)(track & 0xff) << 40 | (index & 0xfffffff) << 12 | check;
    w ^= w >> 25;
    w = w * 0x9e3779b97f4bull & M48;
    w ^= w >> 23;
    w = w * 0xbf58476d1ce5ull & M48;
    w ^= w >> 25;
    return w;
}

static inline void signal_frame(uint32_t track, uint64_t index, float *out) {
    uint64_t w = signal_word(track, index);
    out[0] = (float)((int32_t)((uint32_t)(w >> 24) << 8) >> 8) / 8388608.0f;
    out[1] = (float)((int32_t)((uint32_t)w << 8) >> 8) / 8388608.0f;
}
