#ifndef DESKTOP_AUDIO_H
#define DESKTOP_AUDIO_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Result codes shared with the Blood wrapper. */
#define DESKTOP_AUDIO_OK 0
#define DESKTOP_AUDIO_ERR_ARGS -1
#define DESKTOP_AUDIO_ERR_STATE -2
#define DESKTOP_AUDIO_ERR_ALSA -3
#define DESKTOP_AUDIO_ERR_ALLOC -4
#define DESKTOP_AUDIO_ERR_THREAD -5

/*
 * Opens the ALSA playback stream (default PCM unless DESKTOP_AUDIO_PCM is
 * set), requests interleaved S16_LE at sample_rate/channels, starts the
 * writer thread and exposes a bounded ring buffer.
 */
int desktop_audio_open(uint32_t sample_rate, uint32_t channels);

/* Stops the writer thread, drains/drops the device and frees host state. */
void desktop_audio_close(void);

/*
 * Copies interleaved i16 samples into the ring, applying the optional
 * DC/gain adjustment. sample_count is the number of i16 values, not frames.
 * Complete frames only; an incomplete trailing frame is ignored.
 * Returns the number of input frames written (capped at ring capacity;
 * oldest queued frames are dropped on overflow), or a negative
 * DESKTOP_AUDIO_ERR_* code.
 */
int32_t desktop_audio_queue(const int16_t *samples, uint64_t sample_count);

/* Ring plus ALSA device delay, in bytes (interleaved S16). */
uint64_t desktop_audio_queued_bytes(void);

/* Number of ALSA underrun/recovery events since open. */
uint64_t desktop_audio_underrun_count(void);

/* Volume/mute controls applied after resampling, with a short click-free ramp. */
void desktop_audio_set_volume(int32_t volume_milli);
void desktop_audio_set_muted(int32_t muted);

/*
 * Pause freezes consumption: the writer drops the device state and waits,
 * leaving the ring contents untouched and counting no underruns. Clearing
 * pause resets the underrun counter and restarts the stream on resume.
 */
void desktop_audio_set_paused(int32_t paused);
int32_t desktop_audio_paused(void);

/*
 * Fast-forward keeps consuming queued frames at the normal rate but outputs
 * silence and counts no underruns. Clearing fast-forward resets the underrun
 * counter before normal output resumes. Pause takes precedence if both are set.
 */
void desktop_audio_set_fast_forward(int32_t fast);
int32_t desktop_audio_fast_forward(void);

/* Pure volume scale helper (clamps volume to 0..2000 milli; muted -> 0). */
int16_t desktop_audio_apply_volume(int16_t sample, int32_t volume_milli, int32_t muted);

/*
 * Optional hook: external drift correction in parts-per-million, sign is
 * output-rate direction (positive consumes input faster / raises pitch).
 * Clamped alongside the ring-fill controller.
 */
void desktop_audio_set_drift_ppm(int32_t ppm);

/*
 * Optional hook: generic conversion applied when queuing i16 input:
 * out = clamp((sample - dc_offset) << gain_shift). gain_shift is clamped
 * to 0..8. Default 0,0 is identity; Dust DS biased 10-bit output uses
 * dc_offset=512, gain_shift=6.
 */
void desktop_audio_set_adjust(int32_t dc_offset, int32_t gain_shift);

/* Snapshot of host stream telemetry. */
typedef struct desktop_audio_stats {
    uint64_t queued_frames;
    uint64_t capacity_frames;
    uint64_t underruns;
    uint64_t overflows;
    uint64_t dropped_frames;
    uint32_t latency_ms;
    uint32_t sample_rate;
    int32_t volume_milli;
    int32_t muted;
    int32_t drift_ppm;
    int32_t paused;
    int32_t fast_forward;
} desktop_audio_stats;

void desktop_audio_stats_get(desktop_audio_stats *out);
uint64_t desktop_audio_queued_frames(void);
uint64_t desktop_audio_capacity_frames(void);
uint64_t desktop_audio_overflow_count(void);
uint64_t desktop_audio_dropped_frames(void);
uint32_t desktop_audio_latency_ms(void);
uint32_t desktop_audio_sample_rate(void);
int32_t desktop_audio_volume_milli(void);
int32_t desktop_audio_muted(void);
int32_t desktop_audio_drift_ppm(void);


#ifdef __cplusplus
}
#endif

#endif
