#define _POSIX_C_SOURCE 200809L

#include <errno.h>
#include <signal.h>
#include <stddef.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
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

void dust_uds_close(int fd) {
    if (fd >= 0) {
        close(fd);
    }
}

void dust_uds_cleanup(void) {
    dust_uds_cleanup_path();
}
