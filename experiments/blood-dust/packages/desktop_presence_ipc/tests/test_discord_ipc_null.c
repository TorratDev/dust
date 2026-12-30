#include "discord_ipc.h"

#include <stdint.h>
#include <stdio.h>

int main(void) {
    const uint8_t payload[4] = {1u, 2u, 3u, 4u};
    uint8_t out[4] = {0u, 0u, 0u, 0u};

    if (desktop_presence_ipc_last_error() != DUST_DISCORD_IPC_OK) {
        fprintf(stderr, "FAIL: null initial last_error\n");
        return 1;
    }
    if (desktop_presence_ipc_connect() != 0) {
        fprintf(stderr, "FAIL: null connect did not return 0\n");
        return 2;
    }
    if (desktop_presence_ipc_last_error() != DUST_DISCORD_IPC_ERR_SOCKET) {
        fprintf(stderr, "FAIL: null connect last_error\n");
        return 3;
    }
    if (desktop_presence_ipc_send(1, payload, sizeof(payload)) !=
        DUST_DISCORD_IPC_ERR_SOCKET || desktop_presence_ipc_send(1, NULL, 0u) !=
        DUST_DISCORD_IPC_ERR_SOCKET) {
        fprintf(stderr, "FAIL: null send did not return ERR_SOCKET\n");
        return 4;
    }
    if (desktop_presence_ipc_last_error() != DUST_DISCORD_IPC_ERR_SOCKET) {
        fprintf(stderr, "FAIL: null send last_error\n");
        return 5;
    }
    if (desktop_presence_ipc_send(0, payload, sizeof(payload)) !=
            DUST_DISCORD_IPC_ERR_ARGS ||
        desktop_presence_ipc_send(9, payload, sizeof(payload)) !=
            DUST_DISCORD_IPC_ERR_ARGS ||
        desktop_presence_ipc_send(1, NULL, sizeof(payload)) !=
            DUST_DISCORD_IPC_ERR_ARGS ||
        desktop_presence_ipc_last_error() != DUST_DISCORD_IPC_ERR_ARGS) {
        fprintf(stderr, "FAIL: null send argument validation\n");
        return 6;
    }
    if (desktop_presence_ipc_send(1, payload,
            (uint64_t)DUST_DISCORD_IPC_MAX_FRAME_BYTES + 1u) !=
            DUST_DISCORD_IPC_ERR_TOO_LARGE ||
        desktop_presence_ipc_last_error() != DUST_DISCORD_IPC_ERR_TOO_LARGE) {
        fprintf(stderr, "FAIL: null send max frame check\n");
        return 7;
    }
    if (desktop_presence_ipc_recv(1, out, sizeof(out), 100u) !=
            DUST_DISCORD_IPC_ERR_SOCKET ||
        desktop_presence_ipc_recv(1, NULL, 0u, 0u) !=
            DUST_DISCORD_IPC_ERR_SOCKET ||
        desktop_presence_ipc_last_error() != DUST_DISCORD_IPC_ERR_SOCKET) {
        fprintf(stderr, "FAIL: null recv did not return ERR_SOCKET\n");
        return 8;
    }
    if (desktop_presence_ipc_recv(0, out, sizeof(out), 100u) !=
            DUST_DISCORD_IPC_ERR_ARGS ||
        desktop_presence_ipc_recv(1, NULL, sizeof(out), 100u) !=
            DUST_DISCORD_IPC_ERR_ARGS ||
        desktop_presence_ipc_last_error() != DUST_DISCORD_IPC_ERR_ARGS) {
        fprintf(stderr, "FAIL: null recv argument validation\n");
        return 9;
    }
    if (desktop_presence_ipc_recv(1, out,
            (uint64_t)DUST_DISCORD_IPC_MAX_FRAME_BYTES + 1u, 100u) !=
            DUST_DISCORD_IPC_ERR_TOO_LARGE ||
        desktop_presence_ipc_last_error() != DUST_DISCORD_IPC_ERR_TOO_LARGE) {
        fprintf(stderr, "FAIL: null recv max frame check\n");
        return 10;
    }
    if (desktop_presence_ipc_connect() != 0 ||
        desktop_presence_ipc_last_error() != DUST_DISCORD_IPC_ERR_SOCKET) {
        fprintf(stderr, "FAIL: null reconnect semantics\n");
        return 11;
    }
    desktop_presence_ipc_close(1);
    desktop_presence_ipc_close(0);
    desktop_presence_ipc_close(-1);
    if (desktop_presence_ipc_last_error() != DUST_DISCORD_IPC_ERR_SOCKET) {
        fprintf(stderr, "FAIL: null close changed last_error\n");
        return 12;
    }
    printf("desktop_presence_ipc null C smoke OK\n");
    return 0;
}
