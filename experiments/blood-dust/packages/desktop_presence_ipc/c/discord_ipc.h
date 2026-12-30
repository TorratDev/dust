#ifndef DUST_DISCORD_IPC_H
#define DUST_DISCORD_IPC_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Result codes shared with the Blood wrapper. */
#define DUST_DISCORD_IPC_OK 0
#define DUST_DISCORD_IPC_ERR_ARGS -1
#define DUST_DISCORD_IPC_ERR_TOO_LARGE -2
#define DUST_DISCORD_IPC_ERR_TIMEOUT -3
#define DUST_DISCORD_IPC_ERR_CLOSED -4
#define DUST_DISCORD_IPC_ERR_SOCKET -5

/* Raw frame cap: 8-byte Discord IPC header + 64 KiB payload. */
#define DUST_DISCORD_IPC_MAX_FRAME_BYTES (65544u)
#define DUST_DISCORD_IPC_TIMEOUT_MS 500u

/*
 * Connects to a Discord IPC Unix-domain socket. Honors DUST_DISCORD_IPC_PATH
 * when set; otherwise tries $XDG_RUNTIME_DIR/discord-ipc-0..9,
 * $TMPDIR/discord-ipc-0..9 and /run/user/<uid>/discord-ipc-0..9.
 * Returns a positive handle on success, 0 on failure.
 */
int32_t desktop_presence_ipc_connect(void);

/* Sends the whole buffer; returns len or a negative error code. */
int64_t desktop_presence_ipc_send(int32_t handle, const uint8_t *data, uint64_t len);

/*
 * Receives exactly cap bytes within timeout_ms; returns cap or a negative
 * error code. This layer carries raw bytes only and does not parse frames.
 */
int64_t desktop_presence_ipc_recv(int32_t handle, uint8_t *out, uint64_t cap, uint32_t timeout_ms);

/* Closes the handle; invalid or already-closed handles are ignored. */
void desktop_presence_ipc_close(int32_t handle);

/* Last error code from connect/send/recv (0 after success). */
int32_t desktop_presence_ipc_last_error(void);

#ifdef __cplusplus
}
#endif

#endif
