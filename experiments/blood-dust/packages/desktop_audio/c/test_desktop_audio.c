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

    desktop_audio_stats st;
    desktop_audio_stats_get(&st);
    if (st.capacity_frames != 4096u || st.volume_milli != 1000 ||
        st.muted != 0 || st.drift_ppm != 0 || st.paused != 0 || st.fast_forward != 0) {
        fprintf(stderr, "FAIL: default stats wrong cap=%llu vol=%d muted=%d drift=%d paused=%d ff=%d\n",
                (unsigned long long)st.capacity_frames, st.volume_milli, st.muted, st.drift_ppm,
                st.paused, st.fast_forward);
        desktop_audio_close();
        return 9;
    }
    if (desktop_audio_capacity_frames() != 4096u || st.sample_rate != 32768u) {
        fprintf(stderr, "FAIL: capacity/rate stats wrong\n");
        desktop_audio_close();
        return 10;
    }

    desktop_audio_set_volume(500);
    if (desktop_audio_volume_milli() != 500) {
        fprintf(stderr, "FAIL: volume setter\n");
        desktop_audio_close();
        return 11;
    }
    desktop_audio_set_volume(-10);
    if (desktop_audio_volume_milli() != 0) {
        fprintf(stderr, "FAIL: volume lower clamp\n");
        desktop_audio_close();
        return 12;
    }
    desktop_audio_set_volume(2500);
    if (desktop_audio_volume_milli() != 2000) {
        fprintf(stderr, "FAIL: volume upper clamp\n");
        desktop_audio_close();
        return 13;
    }
    desktop_audio_set_muted(1);
    if (desktop_audio_muted() != 1) {
        fprintf(stderr, "FAIL: mute on\n");
        desktop_audio_close();
        return 14;
    }
    desktop_audio_set_muted(0);
    if (desktop_audio_muted() != 0) {
        fprintf(stderr, "FAIL: mute off\n");
        desktop_audio_close();
        return 15;
    }
    desktop_audio_set_volume(1000);
    if (desktop_audio_apply_volume(1000, 500, 0) != 500 ||
        desktop_audio_apply_volume(1000, 2000, 0) != 2000 ||
        desktop_audio_apply_volume(32767, 2000, 0) != 32767 ||
        desktop_audio_apply_volume(-32768, 2000, 0) != -32768 ||
        desktop_audio_apply_volume(-7, 1000, 0) != -7 ||
        desktop_audio_apply_volume(1000, 1000, 1) != 0 ||
        desktop_audio_apply_volume(32767, 3000, 0) != 32767) {
        fprintf(stderr, "FAIL: volume scaling/clamping/mute helper\n");
        desktop_audio_close();
        return 16;
    }

    desktop_audio_set_adjust(512, 6);
    desktop_audio_set_drift_ppm(50);
    desktop_audio_stats_get(&st);
    if (st.drift_ppm != 50) {
        fprintf(stderr, "FAIL: drift stat\n");
        desktop_audio_close();
        return 17;
    }
    desktop_audio_set_drift_ppm(999999);
    if (desktop_audio_drift_ppm() != 2000) {
        fprintf(stderr, "FAIL: drift clamp stat\n");
        desktop_audio_close();
        return 18;
    }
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

    // Input larger than ring capacity keeps newest cap frames and counts drops.
    int16_t big[5000u * 2u];
    for (size_t i = 0u; i < 5000u; ++i) {
        big[i * 2u] = 512;
        big[i * 2u + 1u] = 512;
    }
    if (desktop_audio_queue(big, 5000u * 2u) != 4096) {
        fprintf(stderr, "FAIL: oversized queue did not cap at capacity\n");
        desktop_audio_close();
        return 19;
    }
    if (desktop_audio_overflow_count() == 0u ||
        desktop_audio_dropped_frames() < 904u) {
        fprintf(stderr, "FAIL: overflow/dropped stats not recorded\n");
        desktop_audio_close();
        return 20;
    }
    desktop_audio_stats_get(&st);
    if (st.overflows != desktop_audio_overflow_count() ||
        st.dropped_frames != desktop_audio_dropped_frames() ||
        st.overflows == 0u || st.dropped_frames < 904u) {
        fprintf(stderr, "FAIL: stats overflow mismatch\n");
        desktop_audio_close();
        return 21;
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
    desktop_audio_stats_get(&st);
    if (st.underruns != desktop_audio_underrun_count() ||
        st.queued_frames != desktop_audio_queued_frames() ||
        st.latency_ms != desktop_audio_latency_ms() ||
        st.queued_frames > 4096u + 1024u) {
        fprintf(stderr, "FAIL: stats consistency mismatch\n");
        desktop_audio_close();
        return 22;
    }
    struct timespec ts = {0, 20000000L};
    nanosleep(&ts, NULL);
    desktop_audio_stats_get(&st);
    if (st.underruns != desktop_audio_underrun_count() || st.sample_rate != 32768u) {
        fprintf(stderr, "FAIL: post-drain stats mismatch\n");
        desktop_audio_close();
        return 23;
    }

    // Pause: ring contents remain queued, no underrun penalty, resume drains.
    desktop_audio_set_paused(2);
    desktop_audio_set_fast_forward(0);
    if (desktop_audio_paused() != 1 || desktop_audio_fast_forward() != 0) {
        fprintf(stderr, "FAIL: pause flag setters\n");
        desktop_audio_close();
        return 24;
    }
    desktop_audio_stats_get(&st);
    if (st.paused != 1 || st.fast_forward != 0) {
        fprintf(stderr, "FAIL: pause stats flags\n");
        desktop_audio_close();
        return 25;
    }
    nanosleep(&ts, NULL);
    uint64_t paused_underruns = desktop_audio_underrun_count();
    if (desktop_audio_queue(stereo, 512u * 2u) != 512) {
        fprintf(stderr, "FAIL: queue while paused\n");
        desktop_audio_close();
        return 26;
    }
    nanosleep(&ts, NULL);
    desktop_audio_stats_get(&st);
    if (st.queued_frames < 512u || desktop_audio_queued_frames() < 512u) {
        fprintf(stderr, "FAIL: ring drained while paused queued=%llu\n",
                (unsigned long long)st.queued_frames);
        desktop_audio_close();
        return 27;
    }
    if (desktop_audio_underrun_count() != paused_underruns) {
        fprintf(stderr, "FAIL: underrun counted during pause\n");
        desktop_audio_close();
        return 28;
    }
    desktop_audio_set_paused(0);
    if (desktop_audio_paused() != 0 || desktop_audio_underrun_count() != 0u) {
        fprintf(stderr, "FAIL: resume did not clear pause/underruns\n");
        desktop_audio_close();
        return 29;
    }
    nanosleep(&ts, NULL);
    desktop_audio_stats_get(&st);
    if (st.paused != 0 || st.queued_frames >= 512u) {
        fprintf(stderr, "FAIL: resume did not drain queued=%llu\n",
                (unsigned long long)st.queued_frames);
        desktop_audio_close();
        return 30;
    }

    // Fast-forward: consumes queued frames while muted without underrun cost.
    desktop_audio_set_fast_forward(1);
    if (desktop_audio_fast_forward() != 1) {
        fprintf(stderr, "FAIL: fast-forward flag setter\n");
        desktop_audio_close();
        return 31;
    }
    desktop_audio_stats_get(&st);
    if (st.fast_forward != 1 || st.paused != 0) {
        fprintf(stderr, "FAIL: fast-forward stats flags\n");
        desktop_audio_close();
        return 32;
    }
    uint64_t ff_underruns = desktop_audio_underrun_count();
    if (desktop_audio_queue(stereo, 512u * 2u) != 512) {
        fprintf(stderr, "FAIL: queue during fast-forward\n");
        desktop_audio_close();
        return 33;
    }
    nanosleep(&ts, NULL);
    desktop_audio_stats_get(&st);
    if (st.queued_frames >= 512u) {
        fprintf(stderr, "FAIL: fast-forward did not consume queued=%llu\n",
                (unsigned long long)st.queued_frames);
        desktop_audio_close();
        return 34;
    }
    if (desktop_audio_underrun_count() != ff_underruns) {
        fprintf(stderr, "FAIL: underrun counted during fast-forward\n");
        desktop_audio_close();
        return 35;
    }
    desktop_audio_set_fast_forward(0);
    if (desktop_audio_fast_forward() != 0 || desktop_audio_underrun_count() != 0u) {
        fprintf(stderr, "FAIL: fast-forward resume did not clear stats\n");
        desktop_audio_close();
        return 36;
    }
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
