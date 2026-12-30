#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <poll.h>
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

// Minimal AF_UNIX byte-stream server for the Blood JSON-RPC dispatcher.
// Framing, dispatch and emulator state stay in Blood; this file only owns
// socket setup, accept/read/write and socket-file cleanup.

static char g_socket_path[sizeof(((struct sockaddr_un *)0)->sun_path)];
static int g_socket_active = 0;
static dev_t g_socket_dev = 0;
static ino_t g_socket_ino = 0;

static void dust_uds_cleanup_path(void) {
    if (!g_socket_active) {
        return;
    }
    struct stat st;
    if (lstat(g_socket_path, &st) == 0 && S_ISSOCK(st.st_mode)
        && st.st_dev == g_socket_dev && st.st_ino == g_socket_ino) {
        unlink(g_socket_path);
    }
    g_socket_active = 0;
}

static void dust_uds_on_signal(int sig) {
    if (g_socket_active) {
        unlink(g_socket_path);
        g_socket_active = 0;
    }
    _exit(128 + sig);
}

static int dust_uds_copy_path(const uint8_t *path, uint64_t len,
                              char out[sizeof(g_socket_path)]) {
    if (!path || len == 0u || len >= sizeof(g_socket_path)) {
        return -EINVAL;
    }
    if (memchr(path, '\0', (size_t)len) != NULL) {
        return -EINVAL;
    }
    memcpy(out, path, (size_t)len);
    out[len] = '\0';
    return 0;
}

static int dust_uds_bind(int fd, const char *path, size_t len) {
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, path, len + 1u);
    socklen_t addr_len = (socklen_t)(offsetof(struct sockaddr_un, sun_path) + len + 1u);
    return bind(fd, (struct sockaddr *)&addr, addr_len);
}

static int dust_uds_stale_socket(const char *path, size_t len) {
    int probe = socket(AF_UNIX, SOCK_STREAM, 0);
    if (probe < 0) {
        return 0;
    }
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    memcpy(addr.sun_path, path, len + 1u);
    socklen_t addr_len = (socklen_t)(offsetof(struct sockaddr_un, sun_path) + len + 1u);
    int rc = connect(probe, (struct sockaddr *)&addr, addr_len);
    int err = errno;
    close(probe);
    return rc != 0 && (err == ECONNREFUSED || err == ENOENT);
}

int dust_uds_listen(const uint8_t *path, uint64_t len) {
    char socket_path[sizeof(g_socket_path)];
    int rc = dust_uds_copy_path(path, len, socket_path);
    if (rc != 0) {
        return rc;
    }

    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        return -errno;
    }

    if (dust_uds_bind(fd, socket_path, (size_t)len) != 0) {
        int err = errno;
        if (err == EADDRINUSE) {
            struct stat st;
            if (lstat(socket_path, &st) == 0 && S_ISSOCK(st.st_mode)
                && dust_uds_stale_socket(socket_path, (size_t)len)
                && unlink(socket_path) == 0
                && dust_uds_bind(fd, socket_path, (size_t)len) == 0) {
                err = 0;
            }
        }
        if (err != 0) {
            close(fd);
            return -err;
        }
    }

    if (listen(fd, 16) != 0) {
        int err = errno;
        close(fd);
        unlink(socket_path);
        return -err;
    }

    struct stat st;
    if (lstat(socket_path, &st) == 0) {
        g_socket_dev = st.st_dev;
        g_socket_ino = st.st_ino;
    }
    memcpy(g_socket_path, socket_path, (size_t)len + 1u);
    g_socket_active = 1;

    signal(SIGPIPE, SIG_IGN);
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_handler = dust_uds_on_signal;
    sigaction(SIGINT, &sa, NULL);
    sigaction(SIGTERM, &sa, NULL);
    atexit(dust_uds_cleanup_path);
    return fd;
}

int dust_uds_accept(int listen_fd) {
    for (;;) {
        int client = accept(listen_fd, NULL, NULL);
        if (client >= 0) {
            return client;
        }
        if (errno == EINTR) {
            continue;
        }
        return -errno;
    }
}

int64_t dust_uds_read(int fd, uint8_t *buf, uint64_t cap) {
    for (;;) {
        ssize_t n = read(fd, buf, (size_t)cap);
        if (n >= 0) {
            return (int64_t)n;
        }
        if (errno == EINTR) {
            continue;
        }
        return -(int64_t)errno;
    }
}

int64_t dust_uds_write(int fd, const uint8_t *buf, uint64_t len) {
    uint64_t off = 0u;
    while (off < len) {
        ssize_t n = write(fd, buf + off, (size_t)(len - off));
        if (n > 0) {
            off += (uint64_t)n;
            continue;
        }
        if (n < 0 && errno == EINTR) {
            continue;
        }
        return -(int64_t)(n < 0 ? errno : EIO);
    }
    return (int64_t)off;
}

// Mirrors MAX_LINE_BYTES in src/main.blood.
#define DUST_UDS_DRAIN_MAX (16u * 1024u * 1024u)
#define DUST_UDS_DRAIN_TIMEOUT_MS 250

static int dust_uds_remaining_ms(const struct timespec *start) {
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0) {
        return 0;
    }
    int64_t sec = (int64_t)(now.tv_sec - start->tv_sec);
    int64_t nsec = (int64_t)(now.tv_nsec - start->tv_nsec);
    int64_t ms = sec * 1000 + nsec / 1000000;
    if (ms <= 0) {
        return DUST_UDS_DRAIN_TIMEOUT_MS;
    }
    if (ms >= DUST_UDS_DRAIN_TIMEOUT_MS) {
        return 0;
    }
    return (int)(DUST_UDS_DRAIN_TIMEOUT_MS - ms);
}

// Send FIN after the queued error response, then discard the unread tail of the
// oversized line so close() does not reset the connection before the client
// reads the response. Does not close fd; uds_close remains the single close point.
// shortcut: drains at most 16 MiB / 250 ms, a client that keeps writing past
// either bound can still see ECONNRESET when uds_close runs.
void dust_uds_finish(int fd) {
    if (fd < 0) {
        return;
    }
    shutdown(fd, SHUT_WR);
    struct timespec start;
    if (clock_gettime(CLOCK_MONOTONIC, &start) != 0) {
        memset(&start, 0, sizeof(start));
    }
    uint64_t drained = 0u;
    uint8_t buf[8192];
    while (drained < DUST_UDS_DRAIN_MAX) {
        int timeout_ms = dust_uds_remaining_ms(&start);
        if (timeout_ms <= 0) {
            break;
        }
        struct pollfd pfd;
        pfd.fd = fd;
        pfd.events = POLLIN;
        pfd.revents = 0;
        int pr = poll(&pfd, 1, timeout_ms);
        if (pr < 0) {
            if (errno == EINTR) {
                continue;
            }
            break;
        }
        if (pr == 0) {
            break;
        }
        if ((pfd.revents & (POLLIN | POLLHUP | POLLERR)) == 0) {
            break;
        }
        size_t want = sizeof(buf);
        uint64_t left = DUST_UDS_DRAIN_MAX - drained;
        if (left < (uint64_t)want) {
            want = (size_t)left;
        }
        ssize_t n = recv(fd, buf, want, MSG_DONTWAIT);
        if (n > 0) {
            drained += (uint64_t)n;
            if (memchr(buf, '\n', (size_t)n) != NULL) {
                break;
            }
            continue;
        }
        if (n == 0) {
            break;
        }
        if (errno == EINTR) {
            continue;
        }
        if (errno == EAGAIN || errno == EWOULDBLOCK) {
            continue;
        }
        break;
    }
}

void dust_uds_close(int fd) {
    if (fd >= 0) {
        close(fd);
    }
}

void dust_uds_cleanup(void) {
    dust_uds_cleanup_path();
}
