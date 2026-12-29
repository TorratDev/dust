#define _POSIX_C_SOURCE 200809L

#include "discord_ipc.h"

#include <errno.h>
#include <pthread.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#define CHECK(cond)                                                          \
    do {                                                                     \
        if (!(cond)) {                                                       \
            fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);  \
            return 1;                                                        \
        }                                                                    \
    } while (0)

enum server_mode {
    SERVER_ECHO_PARTIAL,
    SERVER_HOLD,
    SERVER_CLOSE_NOW,
    SERVER_ACCEPT_ONLY
};

struct server_ctx {
    int listen_fd;
    enum server_mode mode;
};

static uint64_t monotonic_ms(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
        return 0u;
    }
    return (uint64_t)ts.tv_sec * 1000u + (uint64_t)(ts.tv_nsec / 1000000L);
}

static void sleep_ms(unsigned int ms) {
    struct timespec ts;
    ts.tv_sec = (time_t)(ms / 1000u);
    ts.tv_nsec = (long)(ms % 1000u) * 1000000L;
    while (nanosleep(&ts, &ts) != 0 && errno == EINTR) {
    }
}

static int join_path(char *out, size_t cap, const char *dir, const char *name) {
    size_t dlen = strlen(dir);
    size_t nlen = strlen(name);
    if (dlen + 1u + nlen + 1u > cap) {
        return -1;
    }
    memcpy(out, dir, dlen);
    out[dlen] = '/';
    memcpy(out + dlen + 1u, name, nlen + 1u);
    return 0;
}

static int make_listen_socket(const char *path) {
    unlink(path);
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        return -1;
    }
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    if (strlen(path) >= sizeof(addr.sun_path)) {
        close(fd);
        return -1;
    }
    strcpy(addr.sun_path, path);
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        close(fd);
        return -1;
    }
    if (listen(fd, 4) != 0) {
        close(fd);
        return -1;
    }
    return fd;
}

static void *server_thread(void *arg) {
    struct server_ctx *ctx = (struct server_ctx *)arg;
    int client = accept(ctx->listen_fd, NULL, NULL);
    if (client < 0) {
        return (void *)(intptr_t)1;
    }
    int status = 0;
    if (ctx->mode == SERVER_ECHO_PARTIAL) {
        uint8_t req[64];
        size_t off = 0u;
        while (off < sizeof(req)) {
            ssize_t n = read(client, req + off, sizeof(req) - off);
            if (n <= 0) {
                status = 1;
                break;
            }
            off += (size_t)n;
        }
        for (size_t i = 0u; status == 0 && i < sizeof(req); ++i) {
            if (req[i] != (uint8_t)(i * 3u + 1u)) {
                status = 1;
            }
        }
        if (status == 0) {
            const uint8_t reply[10] = {10u, 20u, 30u, 40u, 50u, 60u, 70u, 80u, 90u, 100u};
            if (send(client, reply, 3u, 0) != 3 ||
                send(client, reply + 3u, 4u, 0) != 4 ||
                send(client, reply + 7u, 3u, 0) != 3) {
                status = 1;
            }
        }
    } else if (ctx->mode == SERVER_HOLD) {
        sleep_ms(250u);
    } else if (ctx->mode == SERVER_CLOSE_NOW) {
        /* Close immediately to exercise EOF handling. */
    } else if (ctx->mode == SERVER_ACCEPT_ONLY) {
        uint8_t byte;
        while (read(client, &byte, 1u) > 0) {
        }
    }
    close(client);
    return (void *)(intptr_t)status;
}

static int start_server(const char *path, enum server_mode mode,
                        struct server_ctx *ctx, pthread_t *thread, int *listen_fd) {
    *listen_fd = make_listen_socket(path);
    if (*listen_fd < 0) {
        return -1;
    }
    ctx->listen_fd = *listen_fd;
    ctx->mode = mode;
    if (pthread_create(thread, NULL, server_thread, ctx) != 0) {
        close(*listen_fd);
        *listen_fd = -1;
        return -1;
    }
    return 0;
}

static int finish_server(pthread_t thread, int listen_fd, const char *path) {
    void *ret = NULL;
    int rc = pthread_join(thread, &ret);
    close(listen_fd);
    unlink(path);
    return (rc != 0 || ret != (void *)0) ? -1 : 0;
}

int main(void) {
    char dir[] = "/tmp/dust_discord_ipc_XXXXXX";
    if (mkdtemp(dir) == NULL) {
        fprintf(stderr, "FAIL: mkdtemp\n");
        return 1;
    }
    char path[256];
    struct server_ctx ctx;
    pthread_t thread;
    int listen_fd = -1;
    int rc = 0;

    /* Echo plus partial receives. */
    CHECK(join_path(path, sizeof(path), dir, "echo.sock") == 0);
    CHECK(start_server(path, SERVER_ECHO_PARTIAL, &ctx, &thread, &listen_fd) == 0);
    CHECK(setenv("DUST_DISCORD_IPC_PATH", path, 1) == 0);
    int32_t handle = desktop_presence_ipc_connect();
    CHECK(handle > 0);
    CHECK(desktop_presence_ipc_last_error() == DUST_DISCORD_IPC_OK);
    uint8_t req[64];
    for (size_t i = 0u; i < sizeof(req); ++i) {
        req[i] = (uint8_t)(i * 3u + 1u);
    }
    CHECK(desktop_presence_ipc_send(handle, req, sizeof(req)) == (int64_t)sizeof(req));
    uint8_t reply[10];
    memset(reply, 0, sizeof(reply));
    CHECK(desktop_presence_ipc_recv(handle, reply, sizeof(reply), 500u) == (int64_t)sizeof(reply));
    for (size_t i = 0u; i < sizeof(reply); ++i) {
        CHECK(reply[i] == (uint8_t)((i + 1u) * 10u));
    }
    desktop_presence_ipc_close(handle);
    CHECK(finish_server(thread, listen_fd, path) == 0);

    /* Receive timeout. */
    CHECK(join_path(path, sizeof(path), dir, "hold.sock") == 0);
    CHECK(start_server(path, SERVER_HOLD, &ctx, &thread, &listen_fd) == 0);
    CHECK(setenv("DUST_DISCORD_IPC_PATH", path, 1) == 0);
    handle = desktop_presence_ipc_connect();
    CHECK(handle > 0);
    uint8_t tiny[4];
    uint64_t start_ms = monotonic_ms();
    CHECK(desktop_presence_ipc_recv(handle, tiny, sizeof(tiny), 100u) == DUST_DISCORD_IPC_ERR_TIMEOUT);
    uint64_t elapsed = monotonic_ms() - start_ms;
    CHECK(elapsed >= 80u && elapsed < 1000u);
    CHECK(desktop_presence_ipc_last_error() == DUST_DISCORD_IPC_ERR_TIMEOUT);
    desktop_presence_ipc_close(handle);
    CHECK(finish_server(thread, listen_fd, path) == 0);

    /* Peer closes before full buffer arrives. */
    CHECK(join_path(path, sizeof(path), dir, "eof.sock") == 0);
    CHECK(start_server(path, SERVER_CLOSE_NOW, &ctx, &thread, &listen_fd) == 0);
    CHECK(setenv("DUST_DISCORD_IPC_PATH", path, 1) == 0);
    handle = desktop_presence_ipc_connect();
    CHECK(handle > 0);
    CHECK(desktop_presence_ipc_recv(handle, tiny, sizeof(tiny), 500u) == DUST_DISCORD_IPC_ERR_CLOSED);
    desktop_presence_ipc_close(handle);
    CHECK(finish_server(thread, listen_fd, path) == 0);

    /* Oversized buffers and closed/invalid handles. */
    CHECK(join_path(path, sizeof(path), dir, "size.sock") == 0);
    CHECK(start_server(path, SERVER_ACCEPT_ONLY, &ctx, &thread, &listen_fd) == 0);
    CHECK(setenv("DUST_DISCORD_IPC_PATH", path, 1) == 0);
    handle = desktop_presence_ipc_connect();
    CHECK(handle > 0);
    CHECK(desktop_presence_ipc_send(handle, tiny,
                                    (uint64_t)DUST_DISCORD_IPC_MAX_FRAME_BYTES + 1u) ==
          DUST_DISCORD_IPC_ERR_TOO_LARGE);
    CHECK(desktop_presence_ipc_recv(handle, tiny,
                                    (uint64_t)DUST_DISCORD_IPC_MAX_FRAME_BYTES + 1u, 100u) ==
          DUST_DISCORD_IPC_ERR_TOO_LARGE);
    desktop_presence_ipc_close(handle);
    CHECK(desktop_presence_ipc_send(handle, tiny, sizeof(tiny)) == DUST_DISCORD_IPC_ERR_ARGS);
    CHECK(desktop_presence_ipc_recv(handle, tiny, sizeof(tiny), 10u) == DUST_DISCORD_IPC_ERR_ARGS);
    CHECK(finish_server(thread, listen_fd, path) == 0);

    /* Missing socket fails cleanly. */
    CHECK(join_path(path, sizeof(path), dir, "missing.sock") == 0);
    CHECK(setenv("DUST_DISCORD_IPC_PATH", path, 1) == 0);
    CHECK(desktop_presence_ipc_connect() == 0);
    CHECK(desktop_presence_ipc_last_error() < 0);

    /* Candidate scan via XDG_RUNTIME_DIR/discord-ipc-0..9. */
    CHECK(join_path(path, sizeof(path), dir, "discord-ipc-3") == 0);
    CHECK(start_server(path, SERVER_CLOSE_NOW, &ctx, &thread, &listen_fd) == 0);
    CHECK(unsetenv("DUST_DISCORD_IPC_PATH") == 0);
    CHECK(setenv("XDG_RUNTIME_DIR", dir, 1) == 0);
    handle = desktop_presence_ipc_connect();
    CHECK(handle > 0);
    desktop_presence_ipc_close(handle);
    CHECK(finish_server(thread, listen_fd, path) == 0);

    unlink(path);
    rmdir(dir);
    if (rc == 0) {
        printf("desktop_presence_ipc C smoke OK\n");
    }
    return rc;
}
