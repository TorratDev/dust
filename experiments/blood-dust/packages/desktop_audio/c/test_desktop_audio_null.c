#include "desktop_audio.h"

#include <stdint.h>
#include <stdio.h>
#include <string.h>

static int check_all_zero(const desktop_audio_stats *st) {
    return st->queued_frames == 0u && st->capacity_frames == 0u &&
           st->underruns == 0u && st->overflows == 0u &&
           st->dropped_frames == 0u && st->latency_ms == 0u &&
           st->sample_rate == 0u && st->volume_milli == 0 &&
           st->muted == 0 && st->drift_ppm == 0 &&
           st->paused == 0 && st->fast_forward == 0;
}

int main(void) {
    if (desktop_audio_open(32768u, 2u) != DESKTOP_AUDIO_ERR_STATE) {
        fprintf(stderr, "FAIL: null open did not return ERR_STATE\n");
        return 1;
    }
    desktop_audio_close();
    desktop_audio_close();

    int16_t stereo[4] = {1, 2, 3, 4};
    if (desktop_audio_queue(stereo, 4u) != DESKTOP_AUDIO_ERR_STATE ||
        desktop_audio_queue(NULL, 4u) != DESKTOP_AUDIO_ERR_STATE) {
        fprintf(stderr, "FAIL: null queue did not return ERR_STATE\n");
        return 2;
    }
    if (desktop_audio_queued_bytes() != 0u ||
        desktop_audio_underrun_count() != 0u ||
        desktop_audio_queued_frames() != 0u ||
        desktop_audio_capacity_frames() != 0u ||
        desktop_audio_overflow_count() != 0u ||
        desktop_audio_dropped_frames() != 0u ||
        desktop_audio_latency_ms() != 0u ||
        desktop_audio_sample_rate() != 0u) {
        fprintf(stderr, "FAIL: null getters returned non-zero\n");
        return 3;
    }
    if (desktop_audio_volume_milli() != 0 ||
        desktop_audio_muted() != 0 ||
        desktop_audio_drift_ppm() != 0 ||
        desktop_audio_paused() != 0 ||
        desktop_audio_fast_forward() != 0) {
        fprintf(stderr, "FAIL: null control defaults are not zero\n");
        return 4;
    }

    desktop_audio_set_volume(500);
    desktop_audio_set_muted(1);
    desktop_audio_set_paused(1);
    desktop_audio_set_fast_forward(1);
    desktop_audio_set_drift_ppm(50);
    desktop_audio_set_adjust(512, 6);
    if (desktop_audio_volume_milli() != 0 ||
        desktop_audio_muted() != 0 ||
        desktop_audio_drift_ppm() != 0 ||
        desktop_audio_paused() != 0 ||
        desktop_audio_fast_forward() != 0) {
        fprintf(stderr, "FAIL: null setters changed getter state\n");
        return 5;
    }

    if (desktop_audio_apply_volume(1000, 500, 0) != 500 ||
        desktop_audio_apply_volume(1000, 2000, 0) != 2000 ||
        desktop_audio_apply_volume(32767, 3000, 0) != 32767 ||
        desktop_audio_apply_volume(-32768, 2000, 0) != -32768 ||
        desktop_audio_apply_volume(-7, 1000, 0) != -7 ||
        desktop_audio_apply_volume(1000, 1000, 1) != 0 ||
        desktop_audio_apply_volume(1000, -10, 0) != 0) {
        fprintf(stderr, "FAIL: null apply_volume scaling/mute\n");
        return 6;
    }

    desktop_audio_stats st;
    memset(&st, 0xFF, sizeof(st));
    desktop_audio_stats_get(&st);
    if (!check_all_zero(&st)) {
        fprintf(stderr, "FAIL: null stats_get did not zero fields\n");
        return 7;
    }
    desktop_audio_stats_get(NULL);
    printf("desktop_audio null C smoke OK\n");
    return 0;
}
