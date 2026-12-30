#define _POSIX_C_SOURCE 200809L

#include "discord_ipc.h"

#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#ifndef MSG_NOSIGNAL
#define MSG_NOSIGNAL 0
#endif

#define DIPC_MAX_HANDLES 8
#define DIPC_MAX_CANDIDATES 100
#define DIPC_MAX_PATH 108

/* 0 = free slot, otherwise fd + 1. Handle is slot + 1. */
static int g_fds[DIPC_MAX_HANDLES];
static int32_t g_last_error = DUST_DISCORD_IPC_OK;

static uint64_t monotonic_ms(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
        return 0u;
    }
    return (uint64_t)ts.tv_sec * 1000u + (uint64_t)(ts.tv_nsec / 1000000L);
}

static int poll_until(int fd, short events, uint64_t deadline_ms) {
    for (;;) {
        unsigned long long remaining = 0u;
        uint64_t now = monotonic_ms();
        if (deadline_ms > now) {
            remaining = (unsigned long long)(deadline_ms - now);
            if (remaining > 60000u) {
                remaining = 60000u;
            }
        }
        struct pollfd pfd;
        pfd.fd = fd;
        pfd.events = events;
        pfd.revents = 0;
        int rc = poll(&pfd, 1, (int)remaining);
        if (rc > 0) {
            if ((pfd.revents & (POLLERR | POLLHUP | POLLNVAL)) != 0 &&
                (pfd.revents & events) == 0) {
                return -1;
            }
            return 1;
        }
        if (rc == 0) {
            if (deadline_ms <= monotonic_ms()) {
                return 0;
            }
            continue;
        }
        if (errno == EINTR) {
            continue;
        }
        return -1;
    }
}

static int handle_fd(int32_t handle) {
    if (handle < 1 || handle > DIPC_MAX_HANDLES) {
        return -1;
    }
    int stored = g_fds[handle - 1];
    if (stored == 0) {
        return -1;
    }
    return stored - 1;
}

static int try_connect_path(const char *path) {
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    size_t len = strlen(path);
    if (len == 0u || len >= sizeof(addr.sun_path)) {
        g_last_error = DUST_DISCORD_IPC_ERR_ARGS;
        return -1;
    }
    memcpy(addr.sun_path, path, len + 1u);

    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
        return -1;
    }
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0 || fcntl(fd, F_SETFL, flags | O_NONBLOCK) < 0) {
        close(fd);
        g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
        return -1;
    }
    int fdflags = fcntl(fd, F_GETFD, 0);
    if (fdflags >= 0) {
        (void)fcntl(fd, F_SETFD, fdflags | FD_CLOEXEC);
    }
#ifdef SO_NOSIGPIPE
    int one = 1;
    (void)setsockopt(fd, SOL_SOCKET, SO_NOSIGPIPE, &one, sizeof(one));
#endif

    int rc = connect(fd, (struct sockaddr *)&addr, (socklen_t)sizeof(addr));
    if (rc != 0 && errno != EINPROGRESS && errno != EINTR) {
        close(fd);
        g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
        return -1;
    }
    if (rc != 0) {
        uint64_t deadline = monotonic_ms() + DUST_DISCORD_IPC_TIMEOUT_MS;
        int pr = poll_until(fd, POLLOUT, deadline);
        if (pr == 0) {
            close(fd);
            g_last_error = DUST_DISCORD_IPC_ERR_TIMEOUT;
            return -1;
        }
        if (pr < 0) {
            close(fd);
            g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
            return -1;
        }
        int soerr = 0;
        socklen_t slen = sizeof(soerr);
        if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &soerr, &slen) != 0 || soerr != 0) {
            close(fd);
            g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
            return -1;
        }
    }
    return fd;
}

static void copy_text(char *dst, size_t cap, const char *src) {
    if (cap == 0u) {
        return;
    }
    size_t len = strlen(src);
    if (len >= cap) {
        len = cap - 1u;
    }
    memcpy(dst, src, len);
    dst[len] = '\0';
}

static bool build_candidate_path(char *out, size_t cap, const char *dir, int index) {
    char suffix[32];
    int slen = snprintf(suffix, sizeof(suffix), "/discord-ipc-%d", index);
    if (slen <= 0 || (size_t)slen >= sizeof(suffix)) {
        return false;
    }
    size_t dlen = strlen(dir);
    size_t total = dlen + (size_t)slen;
    if (total + 1u > cap) {
        return false;
    }
    memcpy(out, dir, dlen);
    memcpy(out + dlen, suffix, (size_t)slen + 1u);
    return true;
}

int32_t desktop_presence_ipc_connect(void) {
    g_last_error = DUST_DISCORD_IPC_OK;
    int slot = -1;
    for (int i = 0; i < DIPC_MAX_HANDLES; ++i) {
        if (g_fds[i] == 0) {
            slot = i;
            break;
        }
    }
    if (slot < 0) {
        g_last_error = DUST_DISCORD_IPC_ERR_ARGS;
        return 0;
    }

    int fd = -1;
    const char *override_path = getenv("DUST_DISCORD_IPC_PATH");
    if (override_path != NULL && override_path[0] != '\0') {
        fd = try_connect_path(override_path);
    } else {
        char dirs[3][DIPC_MAX_PATH];
        size_t ndirs = 0u;
        const char *xdg = getenv("XDG_RUNTIME_DIR");
        if (xdg != NULL && xdg[0] != '\0') {
            copy_text(dirs[ndirs], sizeof(dirs[ndirs]), xdg);
            ndirs++;
        }
        const char *tmp = getenv("TMPDIR");
        if (tmp != NULL && tmp[0] != '\0') {
            copy_text(dirs[ndirs], sizeof(dirs[ndirs]), tmp);
            ndirs++;
        }
        char runtime[48];
        int rlen = snprintf(runtime, sizeof(runtime), "/run/user/%lu", (unsigned long)getuid());
        if (rlen > 0 && (size_t)rlen < sizeof(runtime)) {
            copy_text(dirs[ndirs], sizeof(dirs[ndirs]), runtime);
            ndirs++;
        }

        char path[DIPC_MAX_PATH];
        for (size_t d = 0u; d < ndirs && fd < 0; ++d) {
            for (int i = 0; i < 10; ++i) {
                if (!build_candidate_path(path, sizeof(path), dirs[d], i)) {
                    continue;
                }
                fd = try_connect_path(path);
                if (fd >= 0) {
                    break;
                }
            }
        }
    }

    if (fd < 0) {
        if (g_last_error == DUST_DISCORD_IPC_OK) {
            g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
        }
        return 0;
    }
    g_fds[slot] = fd + 1;
    g_last_error = DUST_DISCORD_IPC_OK;
    return (int32_t)(slot + 1);
}

int64_t desktop_presence_ipc_send(int32_t handle, const uint8_t *data, uint64_t len) {
    int fd = handle_fd(handle);
    if (fd < 0 || (len > 0u && data == NULL)) {
        g_last_error = DUST_DISCORD_IPC_ERR_ARGS;
        return DUST_DISCORD_IPC_ERR_ARGS;
    }
    if (len > DUST_DISCORD_IPC_MAX_FRAME_BYTES) {
        g_last_error = DUST_DISCORD_IPC_ERR_TOO_LARGE;
        return DUST_DISCORD_IPC_ERR_TOO_LARGE;
    }
    uint64_t off = 0u;
    uint64_t deadline = monotonic_ms() + DUST_DISCORD_IPC_TIMEOUT_MS;
    while (off < len) {
        ssize_t n = send(fd, data + off, (size_t)(len - off), MSG_NOSIGNAL);
        if (n > 0) {
            off += (uint64_t)n;
            continue;
        }
        if (n == 0) {
            g_last_error = DUST_DISCORD_IPC_ERR_CLOSED;
            return DUST_DISCORD_IPC_ERR_CLOSED;
        }
        if (errno == EINTR) {
            continue;
        }
        if (errno == EAGAIN || errno == EWOULDBLOCK) {
            int pr = poll_until(fd, POLLOUT, deadline);
            if (pr < 0) {
                g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
                return DUST_DISCORD_IPC_ERR_SOCKET;
            }
            if (pr == 0) {
                g_last_error = DUST_DISCORD_IPC_ERR_TIMEOUT;
                return DUST_DISCORD_IPC_ERR_TIMEOUT;
            }
            continue;
        }
        g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
        return DUST_DISCORD_IPC_ERR_SOCKET;
    }
    g_last_error = DUST_DISCORD_IPC_OK;
    return (int64_t)len;
}

int64_t desktop_presence_ipc_recv(int32_t handle, uint8_t *out, uint64_t cap, uint32_t timeout_ms) {
    int fd = handle_fd(handle);
    if (fd < 0 || (cap > 0u && out == NULL)) {
        g_last_error = DUST_DISCORD_IPC_ERR_ARGS;
        return DUST_DISCORD_IPC_ERR_ARGS;
    }
    if (cap > DUST_DISCORD_IPC_MAX_FRAME_BYTES) {
        g_last_error = DUST_DISCORD_IPC_ERR_TOO_LARGE;
        return DUST_DISCORD_IPC_ERR_TOO_LARGE;
    }
    if (cap == 0u) {
        g_last_error = DUST_DISCORD_IPC_OK;
        return 0;
    }
    uint64_t deadline = monotonic_ms() + (uint64_t)timeout_ms;
    uint64_t off = 0u;
    while (off < cap) {
        ssize_t n = recv(fd, out + off, (size_t)(cap - off), 0);
        if (n > 0) {
            off += (uint64_t)n;
            continue;
        }
        if (n == 0) {
            g_last_error = DUST_DISCORD_IPC_ERR_CLOSED;
            return DUST_DISCORD_IPC_ERR_CLOSED;
        }
        if (errno == EINTR) {
            continue;
        }
        if (errno == EAGAIN || errno == EWOULDBLOCK) {
            int pr = poll_until(fd, POLLIN, deadline);
            if (pr < 0) {
                g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
                return DUST_DISCORD_IPC_ERR_SOCKET;
            }
            if (pr == 0) {
                g_last_error = DUST_DISCORD_IPC_ERR_TIMEOUT;
                return DUST_DISCORD_IPC_ERR_TIMEOUT;
            }
            continue;
        }
        g_last_error = DUST_DISCORD_IPC_ERR_SOCKET;
        return DUST_DISCORD_IPC_ERR_SOCKET;
    }
    g_last_error = DUST_DISCORD_IPC_OK;
    return (int64_t)cap;
}

void desktop_presence_ipc_close(int32_t handle) {
    if (handle < 1 || handle > DIPC_MAX_HANDLES) {
        return;
    }
    int slot = handle - 1;
    if (g_fds[slot] == 0) {
        return;
    }
    int fd = g_fds[slot] - 1;
    g_fds[slot] = 0;
    close(fd);
}

int32_t desktop_presence_ipc_last_error(void) {
    return g_last_error;
}
