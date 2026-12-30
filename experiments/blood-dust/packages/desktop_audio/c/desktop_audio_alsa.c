#define _POSIX_C_SOURCE 200809L

#include "desktop_audio.h"

#include <alsa/asoundlib.h>
#include <errno.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

#define DA_PERIOD_FRAMES 128u
#define DA_BUFFER_PERIODS 4u
#define DA_MAX_DRIFT_PPM 2000
#define DA_MAX_CORRECTION_PPM 4000
#define ONE_FRAME_Q32 (1ULL << 32)
#define DA_VOLUME_MAX_MILLI 2000
#define DA_GAIN_Q16_ONE 65536u
#define DA_GAIN_STEP_Q16 1024u

typedef struct {
    int open;
    snd_pcm_t *pcm;
    pthread_t thread;
    int16_t *ring;
    int16_t *outbuf;
    size_t cap_frames;
    size_t target_frames;
    size_t period_frames;
    size_t channels;
    size_t head;
    size_t count;
    uint32_t in_rate;
    uint32_t out_rate;
    int32_t drift_ppm;
    int32_t dc_offset;
    int32_t gain_shift;
    int32_t volume_milli;
    int32_t muted;
    uint64_t overflows;
    uint64_t dropped_frames;
    atomic_bool stop;
    atomic_bool paused;
    atomic_bool fast_forward;
    atomic_bool need_prepare;
    atomic_uint_fast64_t underruns;
    atomic_uint_fast64_t delay_frames;
} DaState;

static DaState g;
static pthread_mutex_t g_lock = PTHREAD_MUTEX_INITIALIZER;
static pthread_cond_t g_cond = PTHREAD_COND_INITIALIZER;

static int32_t clamp_i32(int32_t v, int32_t lo, int32_t hi) {
    if (v < lo) return lo;
    if (v > hi) return hi;
    return v;
}

static int32_t drift_correction_ppm(size_t fill_frames, size_t target_frames, int32_t max_ppm) {
    if (target_frames == 0u || max_ppm <= 0) return 0;
    int64_t err = (int64_t)fill_frames - (int64_t)target_frames;
    int64_t target = (int64_t)target_frames;
    int64_t raw = (err * 1000000LL) / (target * 16LL);
    return clamp_i32((int32_t)raw, -max_ppm, max_ppm);
}

static uint64_t effective_ratio_q32(
    uint32_t in_rate,
    uint32_t out_rate,
    int32_t drift_ppm,
    size_t fill_frames,
    size_t target_frames
) {
    if (in_rate == 0u || out_rate == 0u || in_rate > 1000000u) return 0u;
    uint64_t base = ((uint64_t)in_rate << 32u) / (uint64_t)out_rate;
    if (base == 0u) return 1u;
    int32_t drift = clamp_i32(drift_ppm, -DA_MAX_DRIFT_PPM, DA_MAX_DRIFT_PPM);
    int32_t corr = drift_correction_ppm(fill_frames, target_frames, DA_MAX_CORRECTION_PPM);
    int64_t total_ppm = (int64_t)drift + (int64_t)corr;
    uint64_t scale = (uint64_t)(1000000LL + total_ppm);
    uint64_t whole = (base / 1000000ULL) * scale;
    uint64_t frac = ((base % 1000000ULL) * scale) / 1000000ULL;
    uint64_t ratio = whole + frac;
    return ratio == 0u ? 1u : ratio;
}

static int32_t clamp_volume_milli(int32_t volume_milli) {
    return clamp_i32(volume_milli, 0, DA_VOLUME_MAX_MILLI);
}

static uint32_t volume_gain_q16(int32_t volume_milli, int32_t muted) {
    if (muted != 0) return 0u;
    int32_t v = clamp_volume_milli(volume_milli);
    return (uint32_t)(((int64_t)v * (int64_t)DA_GAIN_Q16_ONE) / 1000LL);
}

static int16_t apply_gain_q16(int16_t sample, uint32_t gain_q16) {
    int64_t v = ((int64_t)sample * (int64_t)gain_q16) / (int64_t)DA_GAIN_Q16_ONE;
    if (v > 32767LL) v = 32767LL;
    if (v < -32768LL) v = -32768LL;
    return (int16_t)v;
}

static int16_t adjust_sample(int16_t sample, int32_t dc_offset, int32_t gain_shift) {
    int32_t shift = clamp_i32(gain_shift, 0, 8);
    int64_t v = ((int64_t)sample - (int64_t)dc_offset) * ((int64_t)1 << shift);
    if (v > 32767LL) v = 32767LL;
    if (v < -32768LL) v = -32768LL;
    return (int16_t)v;
}

static void drop_oldest_locked(size_t frames) {
    if (frames >= g.count) {
        g.head = 0u;
        g.count = 0u;
        return;
    }
    g.head = (g.head + frames) % g.cap_frames;
    g.count -= frames;
}

static void peek_frame_locked(int16_t out[2]) {
    size_t base = g.head * g.channels;
    for (size_t c = 0u; c < g.channels; ++c) {
        out[c] = g.ring[base + c];
    }
}

static void pop_frame_locked(int16_t out[2]) {
    peek_frame_locked(out);
    g.head = (g.head + 1u) % g.cap_frames;
    g.count -= 1u;
}

static int write_chunk(snd_pcm_t *pcm, const int16_t *samples, size_t frames, int muted) {
    size_t off = 0u;
    while (off < frames && !atomic_load(&g.stop)) {
        const int16_t *ptr = samples + off * g.channels;
        snd_pcm_sframes_t n = snd_pcm_writei(pcm, ptr, (snd_pcm_uframes_t)(frames - off));
        if (n < 0) {
            if (n == -EAGAIN || n == -EINTR) {
                continue;
            }
            if (n == -EPIPE || n == -ESTRPIPE) {
                if (!muted && !atomic_load(&g.paused) && !atomic_load(&g.fast_forward)) {
                    atomic_fetch_add(&g.underruns, 1u);
                }
            }
            if (snd_pcm_prepare(pcm) < 0) {
                return -1;
            }
            continue;
        }
        if (n == 0) {
            break;
        }
        off += (size_t)n;
        snd_pcm_sframes_t delay = 0;
        if (snd_pcm_delay(pcm, &delay) == 0 && delay >= 0) {
            atomic_store(&g.delay_frames, (uint64_t)delay);
        }
    }
    return 0;
}

static void *writer_thread(void *arg) {
    (void)arg;
    int16_t cur[2] = {0, 0};
    int have_cur = 0;
    uint64_t phase = 0u;
    size_t channels = g.channels;
    size_t period = g.period_frames;
    uint32_t gain_q16 = DA_GAIN_Q16_ONE;
    int prev_paused = 0;
    int prev_ff = 0;

    pthread_mutex_lock(&g_lock);
    while (!atomic_load(&g.stop)) {
        int paused = atomic_load(&g.paused) ? 1 : 0;
        int ff = atomic_load(&g.fast_forward) ? 1 : 0;

        if (paused) {
            phase = 0u;
            have_cur = 0;
            prev_ff = ff;
            if (!prev_paused) {
                prev_paused = 1;
                pthread_mutex_unlock(&g_lock);
                snd_pcm_drop(g.pcm);
                pthread_mutex_lock(&g_lock);
            }
            while (atomic_load(&g.paused) && !atomic_load(&g.stop)) {
                pthread_cond_wait(&g_cond, &g_lock);
            }
            continue;
        }
        if (prev_paused) {
            prev_paused = 0;
            phase = 0u;
            have_cur = 0;
        }
        if (ff != prev_ff) {
            if (!ff) {
                phase = 0u;
                have_cur = 0;
            }
            prev_ff = ff;
        }
        if (atomic_exchange(&g.need_prepare, false)) {
            pthread_mutex_unlock(&g_lock);
            (void)snd_pcm_prepare(g.pcm);
            pthread_mutex_lock(&g_lock);
            continue;
        }

        size_t fill = g.count + (have_cur ? 1u : 0u);
        uint64_t ratio = effective_ratio_q32(g.in_rate, g.out_rate, g.drift_ppm, fill, g.target_frames);
        uint32_t target_gain = ff ? 0u : volume_gain_q16(g.volume_milli, g.muted);
        size_t out_frames = 0u;

        while (out_frames < period) {
            if (!have_cur) {
                if (g.count == 0u) break;
                pop_frame_locked(cur);
                have_cur = 1;
                phase = 0u;
            }
            if (g.count == 0u) {
                break;
            }
            if (gain_q16 < target_gain) {
                gain_q16 += DA_GAIN_STEP_Q16;
                if (gain_q16 > target_gain) gain_q16 = target_gain;
            } else if (gain_q16 > target_gain) {
                if (gain_q16 > target_gain + DA_GAIN_STEP_Q16) {
                    gain_q16 -= DA_GAIN_STEP_Q16;
                } else {
                    gain_q16 = target_gain;
                }
            }
            int16_t next[2] = {0, 0};
            peek_frame_locked(next);
            uint64_t frac = phase >> 16u;
            int16_t *dst = g.outbuf + out_frames * channels;
            for (size_t c = 0u; c < channels; ++c) {
                int64_t diff = (int64_t)next[c] - (int64_t)cur[c];
                int64_t val = (int64_t)cur[c] + (diff * (int64_t)frac) / 65536LL;
                if (val > 32767LL) val = 32767LL;
                if (val < -32768LL) val = -32768LL;
                dst[c] = ff ? 0 : apply_gain_q16((int16_t)val, gain_q16);
            }
            out_frames += 1u;
            phase += ratio;
            while (phase >= ONE_FRAME_Q32) {
                if (g.count == 0u) {
                    have_cur = 0;
                    phase = 0u;
                    break;
                }
                pop_frame_locked(cur);
                phase -= ONE_FRAME_Q32;
            }
        }

        if (out_frames == 0u) {
            pthread_cond_wait(&g_cond, &g_lock);
            continue;
        }
        pthread_mutex_unlock(&g_lock);
        (void)write_chunk(g.pcm, g.outbuf, out_frames, ff);
        pthread_mutex_lock(&g_lock);
    }
    pthread_mutex_unlock(&g_lock);
    return NULL;
}

int desktop_audio_open(uint32_t sample_rate, uint32_t channels) {
    if (sample_rate < 8000u || sample_rate > 192000u || channels < 1u || channels > 2u) {
        return DESKTOP_AUDIO_ERR_ARGS;
    }
    if (g.open) {
        return DESKTOP_AUDIO_ERR_STATE;
    }

    const char *device = getenv("DESKTOP_AUDIO_PCM");
    if (device == NULL || device[0] == '\0') {
        device = "default";
    }

    snd_pcm_t *pcm = NULL;
    int err = snd_pcm_open(&pcm, device, SND_PCM_STREAM_PLAYBACK, 0);
    if (err < 0) {
        return DESKTOP_AUDIO_ERR_ALSA;
    }

    snd_pcm_hw_params_t *hw = NULL;
    if (snd_pcm_hw_params_malloc(&hw) < 0) {
        snd_pcm_close(pcm);
        return DESKTOP_AUDIO_ERR_ALSA;
    }
    err = snd_pcm_hw_params_any(pcm, hw);
    if (err >= 0) err = snd_pcm_hw_params_set_access(pcm, hw, SND_PCM_ACCESS_RW_INTERLEAVED);
    if (err >= 0) err = snd_pcm_hw_params_set_format(pcm, hw, SND_PCM_FORMAT_S16_LE);
    if (err >= 0) err = snd_pcm_hw_params_set_channels(pcm, hw, channels);

    unsigned int rate = sample_rate;
    if (err >= 0) err = snd_pcm_hw_params_set_rate_near(pcm, hw, &rate, NULL);

    snd_pcm_uframes_t period = DA_PERIOD_FRAMES;
    if (err >= 0) err = snd_pcm_hw_params_set_period_size_near(pcm, hw, &period, NULL);
    snd_pcm_uframes_t buffer = period * DA_BUFFER_PERIODS;
    if (err >= 0) err = snd_pcm_hw_params_set_buffer_size_near(pcm, hw, &buffer);
    if (err >= 0) err = snd_pcm_hw_params(pcm, hw);

    if (err >= 0) {
        err = snd_pcm_hw_params_get_rate(hw, &rate, NULL);
    }
    if (err >= 0) {
        err = snd_pcm_hw_params_get_period_size(hw, &period, NULL);
    }
    snd_pcm_hw_params_free(hw);
    if (err < 0 || rate == 0u || period == 0u) {
        snd_pcm_close(pcm);
        return DESKTOP_AUDIO_ERR_ALSA;
    }

    size_t cap_frames = (size_t)sample_rate / 8u;
    if (cap_frames < 1024u) cap_frames = 1024u;
    if (cap_frames > 32768u) cap_frames = 32768u;
    size_t target_frames = cap_frames / 16u;
    if (target_frames < 64u) target_frames = 64u;
    size_t period_frames = (size_t)period;
    if (period_frames > 1024u) period_frames = 1024u;

    int16_t *ring = (int16_t *)calloc(cap_frames * channels, sizeof(int16_t));
    int16_t *outbuf = (int16_t *)calloc(period_frames * channels, sizeof(int16_t));
    if (ring == NULL || outbuf == NULL) {
        free(ring);
        free(outbuf);
        snd_pcm_close(pcm);
        return DESKTOP_AUDIO_ERR_ALLOC;
    }

    pthread_mutex_lock(&g_lock);
    g.pcm = pcm;
    g.ring = ring;
    g.outbuf = outbuf;
    g.cap_frames = cap_frames;
    g.target_frames = target_frames;
    g.period_frames = period_frames;
    g.channels = channels;
    g.head = 0u;
    g.count = 0u;
    g.in_rate = sample_rate;
    g.out_rate = rate;
    g.drift_ppm = 0;
    g.dc_offset = 0;
    g.gain_shift = 0;
    g.volume_milli = 1000;
    g.muted = 0;
    g.overflows = 0u;
    g.dropped_frames = 0u;
    atomic_init(&g.stop, false);
    atomic_init(&g.paused, false);
    atomic_init(&g.fast_forward, false);
    atomic_init(&g.need_prepare, false);
    atomic_init(&g.underruns, 0u);
    atomic_init(&g.delay_frames, 0u);
    g.open = 1;
    pthread_mutex_unlock(&g_lock);

    if (pthread_create(&g.thread, NULL, writer_thread, NULL) != 0) {
        pthread_mutex_lock(&g_lock);
        g.open = 0;
        g.pcm = NULL;
        g.ring = NULL;
        g.outbuf = NULL;
        pthread_mutex_unlock(&g_lock);
        free(ring);
        free(outbuf);
        snd_pcm_close(pcm);
        return DESKTOP_AUDIO_ERR_THREAD;
    }
    return DESKTOP_AUDIO_OK;
}

void desktop_audio_close(void) {
    pthread_mutex_lock(&g_lock);
    if (!g.open) {
        pthread_mutex_unlock(&g_lock);
        return;
    }
    g.open = 0;
    atomic_store(&g.stop, true);
    pthread_cond_broadcast(&g_cond);
    pthread_mutex_unlock(&g_lock);

    pthread_join(g.thread, NULL);

    if (g.pcm != NULL) {
        snd_pcm_drop(g.pcm);
        snd_pcm_close(g.pcm);
    }
    free(g.ring);
    free(g.outbuf);
    pthread_mutex_lock(&g_lock);
    g.pcm = NULL;
    g.ring = NULL;
    g.outbuf = NULL;
    g.cap_frames = 0u;
    g.target_frames = 0u;
    g.period_frames = 0u;
    g.channels = 0u;
    g.head = 0u;
    g.count = 0u;
    g.overflows = 0u;
    g.dropped_frames = 0u;
    atomic_store(&g.paused, false);
    atomic_store(&g.fast_forward, false);
    atomic_store(&g.need_prepare, false);
    atomic_store(&g.delay_frames, 0u);
    pthread_mutex_unlock(&g_lock);
}

int32_t desktop_audio_queue(const int16_t *samples, uint64_t sample_count) {
    if (samples == NULL) {
        return DESKTOP_AUDIO_ERR_ARGS;
    }
    pthread_mutex_lock(&g_lock);
    if (!g.open) {
        pthread_mutex_unlock(&g_lock);
        return DESKTOP_AUDIO_ERR_STATE;
    }
    size_t channels = g.channels;
    uint64_t frames64 = sample_count / (uint64_t)channels;
    if (frames64 == 0u) {
        pthread_mutex_unlock(&g_lock);
        return 0;
    }
    size_t cap = g.cap_frames;
    size_t src_frame = 0u;
    size_t frames = (size_t)frames64;
    uint64_t dropped = 0u;
    if (frames64 > (uint64_t)cap) {
        src_frame = (size_t)(frames64 - (uint64_t)cap);
        dropped = frames64 - (uint64_t)cap;
        frames = cap;
    }
    if (frames == cap) {
        dropped += (uint64_t)g.count;
        g.head = 0u;
        g.count = 0u;
    } else if (g.count + frames > cap) {
        size_t drop = g.count + frames - cap;
        drop_oldest_locked(drop);
        dropped += (uint64_t)drop;
    }
    if (dropped > 0u) {
        g.overflows += 1u;
        g.dropped_frames += dropped;
    }

    int32_t dc = g.dc_offset;
    int32_t shift = g.gain_shift;
    size_t tail = (g.head + g.count) % cap;
    for (size_t f = 0u; f < frames; ++f) {
        size_t slot = (tail + f) % cap;
        const int16_t *src = samples + (src_frame + f) * channels;
        int16_t *dst = g.ring + slot * channels;
        for (size_t c = 0u; c < channels; ++c) {
            dst[c] = adjust_sample(src[c], dc, shift);
        }
    }
    g.count += frames;
    pthread_cond_signal(&g_cond);
    pthread_mutex_unlock(&g_lock);
    return (int32_t)(frames <= (size_t)INT32_MAX ? frames : (size_t)INT32_MAX);
}

uint64_t desktop_audio_queued_bytes(void) {
    pthread_mutex_lock(&g_lock);
    if (!g.open) {
        pthread_mutex_unlock(&g_lock);
        return 0u;
    }
    size_t frames = g.count + (size_t)atomic_load(&g.delay_frames);
    size_t bytes = frames * g.channels * sizeof(int16_t);
    pthread_mutex_unlock(&g_lock);
    return (uint64_t)bytes;
}

uint64_t desktop_audio_underrun_count(void) {
    return (uint64_t)atomic_load(&g.underruns);
}

void desktop_audio_set_drift_ppm(int32_t ppm) {
    pthread_mutex_lock(&g_lock);
    g.drift_ppm = clamp_i32(ppm, -DA_MAX_DRIFT_PPM, DA_MAX_DRIFT_PPM);
    pthread_mutex_unlock(&g_lock);
}

void desktop_audio_set_adjust(int32_t dc_offset, int32_t gain_shift) {
    pthread_mutex_lock(&g_lock);
    g.dc_offset = dc_offset;
    g.gain_shift = clamp_i32(gain_shift, 0, 8);
    pthread_mutex_unlock(&g_lock);
}

void desktop_audio_set_volume(int32_t volume_milli) {
    pthread_mutex_lock(&g_lock);
    g.volume_milli = clamp_volume_milli(volume_milli);
    pthread_mutex_unlock(&g_lock);
}

void desktop_audio_set_muted(int32_t muted) {
    pthread_mutex_lock(&g_lock);
    g.muted = muted != 0 ? 1 : 0;
    pthread_mutex_unlock(&g_lock);
}

void desktop_audio_set_paused(int32_t paused) {
    bool next = paused != 0;
    pthread_mutex_lock(&g_lock);
    bool prev = atomic_load(&g.paused);
    if (next != prev) {
        atomic_store(&g.paused, next);
        atomic_store(&g.delay_frames, 0u);
        if (!next) {
            atomic_store(&g.underruns, 0u);
            atomic_store(&g.need_prepare, true);
        }
        pthread_cond_broadcast(&g_cond);
    }
    pthread_mutex_unlock(&g_lock);
}

int32_t desktop_audio_paused(void) {
    return atomic_load(&g.paused) ? 1 : 0;
}

void desktop_audio_set_fast_forward(int32_t fast) {
    bool next = fast != 0;
    pthread_mutex_lock(&g_lock);
    bool prev = atomic_load(&g.fast_forward);
    if (next != prev) {
        atomic_store(&g.fast_forward, next);
        atomic_store(&g.delay_frames, 0u);
        if (!next) {
            atomic_store(&g.underruns, 0u);
            atomic_store(&g.need_prepare, true);
        }
        pthread_cond_broadcast(&g_cond);
    }
    pthread_mutex_unlock(&g_lock);
}

int32_t desktop_audio_fast_forward(void) {
    return atomic_load(&g.fast_forward) ? 1 : 0;
}

int16_t desktop_audio_apply_volume(int16_t sample, int32_t volume_milli, int32_t muted) {
    return apply_gain_q16(sample, volume_gain_q16(volume_milli, muted));
}

int32_t desktop_audio_volume_milli(void) {
    pthread_mutex_lock(&g_lock);
    int32_t v = g.volume_milli;
    pthread_mutex_unlock(&g_lock);
    return v;
}

int32_t desktop_audio_muted(void) {
    pthread_mutex_lock(&g_lock);
    int32_t m = g.muted;
    pthread_mutex_unlock(&g_lock);
    return m;
}

int32_t desktop_audio_drift_ppm(void) {
    pthread_mutex_lock(&g_lock);
    int32_t ppm = g.drift_ppm;
    pthread_mutex_unlock(&g_lock);
    return ppm;
}

static uint64_t queued_frames_locked(void) {
    if (!g.open) return 0u;
    return (uint64_t)(g.count + (size_t)atomic_load(&g.delay_frames));
}

static uint32_t latency_ms_locked(uint64_t frames) {
    if (!g.open || g.out_rate == 0u) return 0u;
    uint64_t ms = (frames * 1000u) / (uint64_t)g.out_rate;
    if (ms > (uint64_t)UINT32_MAX) ms = (uint64_t)UINT32_MAX;
    return (uint32_t)ms;
}

uint64_t desktop_audio_queued_frames(void) {
    pthread_mutex_lock(&g_lock);
    uint64_t frames = queued_frames_locked();
    pthread_mutex_unlock(&g_lock);
    return frames;
}

uint64_t desktop_audio_capacity_frames(void) {
    pthread_mutex_lock(&g_lock);
    uint64_t cap = g.open ? (uint64_t)g.cap_frames : 0u;
    pthread_mutex_unlock(&g_lock);
    return cap;
}

uint64_t desktop_audio_overflow_count(void) {
    pthread_mutex_lock(&g_lock);
    uint64_t n = g.open ? g.overflows : 0u;
    pthread_mutex_unlock(&g_lock);
    return n;
}

uint64_t desktop_audio_dropped_frames(void) {
    pthread_mutex_lock(&g_lock);
    uint64_t n = g.open ? g.dropped_frames : 0u;
    pthread_mutex_unlock(&g_lock);
    return n;
}

uint32_t desktop_audio_latency_ms(void) {
    pthread_mutex_lock(&g_lock);
    uint32_t ms = latency_ms_locked(queued_frames_locked());
    pthread_mutex_unlock(&g_lock);
    return ms;
}

uint32_t desktop_audio_sample_rate(void) {
    pthread_mutex_lock(&g_lock);
    uint32_t rate = g.open ? g.out_rate : 0u;
    pthread_mutex_unlock(&g_lock);
    return rate;
}

void desktop_audio_stats_get(desktop_audio_stats *out) {
    if (out == NULL) return;
    memset(out, 0, sizeof(*out));
    pthread_mutex_lock(&g_lock);
    out->underruns = (uint64_t)atomic_load(&g.underruns);
    out->volume_milli = g.volume_milli;
    out->muted = g.muted;
    out->drift_ppm = g.drift_ppm;
    out->paused = atomic_load(&g.paused) ? 1 : 0;
    out->fast_forward = atomic_load(&g.fast_forward) ? 1 : 0;
    if (g.open) {
        uint64_t frames = queued_frames_locked();
        out->queued_frames = frames;
        out->capacity_frames = (uint64_t)g.cap_frames;
        out->overflows = g.overflows;
        out->dropped_frames = g.dropped_frames;
        out->latency_ms = latency_ms_locked(frames);
        out->sample_rate = g.out_rate;
    }
    pthread_mutex_unlock(&g_lock);
}
