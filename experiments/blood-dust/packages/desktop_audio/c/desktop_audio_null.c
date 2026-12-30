#include "desktop_audio.h"

#include <stddef.h>
#include <stdint.h>
#include <string.h>

int desktop_audio_open(uint32_t sample_rate, uint32_t channels) {
    (void)sample_rate;
    (void)channels;
    return DESKTOP_AUDIO_ERR_STATE;
}

void desktop_audio_close(void) {}

int32_t desktop_audio_queue(const int16_t *samples, uint64_t sample_count) {
    (void)samples;
    (void)sample_count;
    return DESKTOP_AUDIO_ERR_STATE;
}

uint64_t desktop_audio_queued_bytes(void) { return 0u; }
uint64_t desktop_audio_underrun_count(void) { return 0u; }

void desktop_audio_set_volume(int32_t volume_milli) { (void)volume_milli; }
void desktop_audio_set_muted(int32_t muted) { (void)muted; }
void desktop_audio_set_paused(int32_t paused) { (void)paused; }
int32_t desktop_audio_paused(void) { return 0; }
void desktop_audio_set_fast_forward(int32_t fast) { (void)fast; }
int32_t desktop_audio_fast_forward(void) { return 0; }
void desktop_audio_set_drift_ppm(int32_t ppm) { (void)ppm; }
void desktop_audio_set_adjust(int32_t dc_offset, int32_t gain_shift) {
    (void)dc_offset;
    (void)gain_shift;
}

int16_t desktop_audio_apply_volume(int16_t sample, int32_t volume_milli, int32_t muted) {
    if (muted != 0) {
        return 0;
    }
    int32_t volume = volume_milli;
    if (volume < 0) volume = 0;
    if (volume > 2000) volume = 2000;
    int64_t out = ((int64_t)sample * (int64_t)volume) / 1000;
    if (out > 32767) out = 32767;
    if (out < -32768) out = -32768;
    return (int16_t)out;
}

uint64_t desktop_audio_queued_frames(void) { return 0u; }
uint64_t desktop_audio_capacity_frames(void) { return 0u; }
uint64_t desktop_audio_overflow_count(void) { return 0u; }
uint64_t desktop_audio_dropped_frames(void) { return 0u; }
uint32_t desktop_audio_latency_ms(void) { return 0u; }
uint32_t desktop_audio_sample_rate(void) { return 0u; }
int32_t desktop_audio_volume_milli(void) { return 0; }
int32_t desktop_audio_muted(void) { return 0; }
int32_t desktop_audio_drift_ppm(void) { return 0; }

void desktop_audio_stats_get(desktop_audio_stats *out) {
    if (out == NULL) {
        return;
    }
    memset(out, 0, sizeof(*out));
}
