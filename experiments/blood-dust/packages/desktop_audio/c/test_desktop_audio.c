#define _POSIX_C_SOURCE 200809L

#include "desktop_audio.h"

#include <stdint.h>
#include <stdio.h>
#include <time.h>

int main(void) {
    if (desktop_audio_open(0u, 2u) >= 0) {
        fprintf(stderr, "FAIL: open accepted zero sample rate\n");
        return 1;
    }
    if (desktop_audio_open(32768u, 0u) >= 0) {
        fprintf(stderr, "FAIL: open accepted zero channels\n");
        return 1;
    }
    if (desktop_audio_open(32768u, 3u) >= 0) {
        fprintf(stderr, "FAIL: open accepted non-stereo channel count\n");
        return 1;
    }
    int rc = desktop_audio_open(32768u, 2u);
    if (rc != DESKTOP_AUDIO_OK) {
        fprintf(stderr, "FAIL: open(32768, 2) = %d\n", rc);
        return 2;
    }
    if (desktop_audio_open(32768u, 2u) >= 0) {
        fprintf(stderr, "FAIL: double open accepted\n");
        desktop_audio_close();
        return 3;
    }

    desktop_audio_set_adjust(512, 6);
    desktop_audio_set_drift_ppm(50);

    int16_t stereo[512u * 2u];
    for (size_t i = 0u; i < 512u; ++i) {
        stereo[i * 2u] = (int16_t)(512u + (i % 256u) - 128);
        stereo[i * 2u + 1u] = 512;
    }
    int32_t frames = desktop_audio_queue(stereo, 512u * 2u);
    if (frames != 512) {
        fprintf(stderr, "FAIL: queue returned %d, want 512\n", frames);
        desktop_audio_close();
        return 4;
    }
    int16_t partial[3] = {512, 512, 512};
    if (desktop_audio_queue(partial, 3u) != 1) {
        fprintf(stderr, "FAIL: partial frame was not floored\n");
        desktop_audio_close();
        return 5;
    }
    for (int i = 0; i < 16; ++i) {
        if (desktop_audio_queue(stereo, 512u * 2u) != 512) {
            fprintf(stderr, "FAIL: burst queue failed\n");
            desktop_audio_close();
            return 6;
        }
    }
    (void)desktop_audio_queued_bytes();
    (void)desktop_audio_underrun_count();
    struct timespec ts = {0, 20000000L};
    nanosleep(&ts, NULL);
    desktop_audio_close();

    if (desktop_audio_queue(stereo, 512u * 2u) >= 0) {
        fprintf(stderr, "FAIL: queue accepted after close\n");
        return 7;
    }
    if (desktop_audio_queued_bytes() != 0u) {
        fprintf(stderr, "FAIL: queued_bytes not reset on close\n");
        return 8;
    }
    printf("desktop_audio C smoke OK\n");
    return 0;
}
