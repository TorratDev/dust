#define _POSIX_C_SOURCE 200809L

#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <signal.h>
#include <stdint.h>
#include <string.h>
#include <sys/socket.h>
#include <unistd.h>

// Thin host I/O shim for the GDB RSP server. Framing, protocol and emulator
// state live in Blood; this file only owns the localhost listener and raw
// fd read/write/close primitives (also used for stdio fds 0/1).

int gdb_socket_listen(uint32_t port) {
    if (port == 0u || port > 65535u) {
        return -EINVAL;
    }
    signal(SIGPIPE, SIG_IGN);
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) {
        return -errno;
    }
    int one = 1;
    if (setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one)) != 0) {
        int err = errno;
        close(fd);
        return -err;
    }
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    addr.sin_port = htons((uint16_t)port);
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        int err = errno;
        close(fd);
        return -err;
    }
    if (listen(fd, 4) != 0) {
        int err = errno;
        close(fd);
        return -err;
    }
    return fd;
}

int gdb_socket_accept(int listen_fd) {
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

int64_t gdb_fd_read(int fd, uint8_t *buf, uint64_t cap) {
    if (cap == 0u) {
        return 0;
    }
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

int64_t gdb_fd_write(int fd, const uint8_t *buf, uint64_t len) {
    signal(SIGPIPE, SIG_IGN);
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

void gdb_fd_close(int fd) {
    if (fd >= 0) {
        close(fd);
    }
}
