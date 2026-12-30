#include "discord_ipc.h"

#include <stddef.h>
#include <stdint.h>

#define DIPC_NULL_MAX_HANDLES 8

static int32_t g_last_error = DUST_DISCORD_IPC_OK;

int32_t desktop_presence_ipc_connect(void) {
    g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
    return 0;
}

int64_t desktop_presence_ipc_send(int32_t handle, const uint8_t *data, uint64_t len) {
    if (handle < 1 || handle > DIPC_NULL_MAX_HANDLES || (len > 0u && data == NULL)) {
        g_last_error = DUST_DISCORD_IPC_ERR_ARGS;
        return DUST_DISCORD_IPC_ERR_ARGS;
    }
    if (len > DUST_DISCORD_IPC_MAX_FRAME_BYTES) {
        g_last_error = DUST_DISCORD_IPC_ERR_TOO_LARGE;
        return DUST_DISCORD_IPC_ERR_TOO_LARGE;
    }
    g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
    return DUST_DISCORD_IPC_ERR_SOCKET;
}

int64_t desktop_presence_ipc_recv(int32_t handle, uint8_t *out, uint64_t cap, uint32_t timeout_ms) {
    (void)timeout_ms;
    if (handle < 1 || handle > DIPC_NULL_MAX_HANDLES || (cap > 0u && out == NULL)) {
        g_last_error = DUST_DISCORD_IPC_ERR_ARGS;
        return DUST_DISCORD_IPC_ERR_ARGS;
    }
    if (cap > DUST_DISCORD_IPC_MAX_FRAME_BYTES) {
        g_last_error = DUST_DISCORD_IPC_ERR_TOO_LARGE;
        return DUST_DISCORD_IPC_ERR_TOO_LARGE;
    }
    g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
    return DUST_DISCORD_IPC_ERR_SOCKET;
}

void desktop_presence_ipc_close(int32_t handle) {
    (void)handle;
}

int32_t desktop_presence_ipc_last_error(void) {
    return g_last_error;
}
