#include "discord_ipc.h"

#include <stdint.h>

static int32_t g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;

int32_t desktop_presence_ipc_connect(void) {
    g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
    return 0;
}

int64_t desktop_presence_ipc_send(int32_t handle, const uint8_t *data, uint64_t len) {
    (void)handle;
    (void)data;
    (void)len;
    g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
    return DUST_DISCORD_IPC_ERR_SOCKET;
}

int64_t desktop_presence_ipc_recv(int32_t handle, uint8_t *out, uint64_t cap, uint32_t timeout_ms) {
    (void)handle;
    (void)out;
    (void)cap;
    (void)timeout_ms;
    g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
    return DUST_DISCORD_IPC_ERR_SOCKET;
}

void desktop_presence_ipc_close(int32_t handle) {
    (void)handle;
}

int32_t desktop_presence_ipc_last_error(void) {
    return g_last_error;
}
