/* Bounded public ScreenCaptureKit Float32 PCM -> wire S16LE conversion.
 * Pure conversion helper; never a microphone or synthetic capture source. */
#include <stddef.h>
#include <stdint.h>
#include <math.h>
int foss_sck_pcm_to_s16le(const float *first, const float *second, size_t frames,
                        int planar, uint8_t *output, size_t capacity) {
    if (!first || !output || !frames || frames > 48000 ||
        capacity < frames * 4 || (planar && !second)) return -1;
    for (size_t i = 0; i < frames; ++i) for (size_t channel = 0; channel < 2; ++channel) {
        float sample = planar ? (channel ? second[i] : first[i]) : first[i * 2 + channel];
        if (!isfinite(sample)) sample = 0;
        sample = fmaxf(-1, fminf(1, sample));
        int32_t signed_value = (int32_t)lrintf(sample * (sample < 0 ? 32768 : 32767));
        uint16_t value = (uint16_t)(int16_t)signed_value;
        size_t offset = i * 4 + channel * 2;
        output[offset] = (uint8_t)value;
        output[offset + 1] = (uint8_t)(value >> 8);
    }
    return 0;
}
