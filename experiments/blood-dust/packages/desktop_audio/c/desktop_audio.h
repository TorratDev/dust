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

#ifdef __cplusplus
}
#endif

#endif
