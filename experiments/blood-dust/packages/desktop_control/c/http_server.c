#define _POSIX_C_SOURCE 200809L

#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <poll.h>
#include <signal.h>
#include <stdint.h>
#include <string.h>
#include <sys/socket.h>
#include <time.h>
#include <unistd.h>

// Minimal loopback TCP server for the Blood HTTP transport.
// HTTP parsing, routing, JSON-RPC dispatch and emulator state stay in Blood;
// this file only owns bind/listen/accept and raw fd read/write/close.

int dust_http_listen(uint32_t port) {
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
    if (listen(fd, 16) != 0) {
        int err = errno;
        close(fd);
        return -err;
    }
    return fd;
}

int dust_http_accept(int listen_fd) {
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

int64_t dust_http_read(int fd, uint8_t *buf, uint64_t cap) {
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

int64_t dust_http_write(int fd, const uint8_t *buf, uint64_t len) {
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

void dust_http_close(int fd) {
    if (fd >= 0) {
        close(fd);
    }
}

// Mirrors MAX_HTTP_DRAIN_BYTES in src/http.blood: oversized requests report
// MAX_HTTP_BODY_BYTES + 1, so the drain cap must absorb that full sentinel body.
#define DUST_HTTP_DRAIN_MAX (16u * 1024u * 1024u + 1u)
#define DUST_HTTP_DRAIN_TIMEOUT_MS 250

static int dust_http_elapsed_ms(const struct timespec *start) {
    if (start->tv_sec == 0 && start->tv_nsec == 0) {
        return DUST_HTTP_DRAIN_TIMEOUT_MS;
    }
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0) {
        return DUST_HTTP_DRAIN_TIMEOUT_MS;
    }
    int64_t sec = (int64_t)(now.tv_sec - start->tv_sec);
    int64_t nsec = (int64_t)(now.tv_nsec - start->tv_nsec);
    int64_t ms = sec * 1000 + nsec / 1000000;
    if (ms < 0) {
        return 0;
    }
    if (ms > DUST_HTTP_DRAIN_TIMEOUT_MS) {
        return DUST_HTTP_DRAIN_TIMEOUT_MS;
    }
    return (int)ms;
}

// Send FIN for the queued response, then discard bounded request body bytes so
// close() does not reset the connection before the client reads the response.
void dust_http_finish(int fd, uint64_t remaining) {
    if (fd < 0) {
        return;
    }
    shutdown(fd, SHUT_WR);
    uint64_t cap = DUST_HTTP_DRAIN_MAX;
    if (remaining > 0u) {
        cap = remaining < DUST_HTTP_DRAIN_MAX ? remaining : DUST_HTTP_DRAIN_MAX;
    }
    uint64_t drained = 0u;
    uint8_t buf[8192];
    struct timespec start;
    if (clock_gettime(CLOCK_MONOTONIC, &start) != 0) {
        memset(&start, 0, sizeof(start));
    }
    while (drained < cap) {
        int timeout_ms = 0;
        if (remaining > 0u) {
            int elapsed = dust_http_elapsed_ms(&start);
            if (elapsed >= DUST_HTTP_DRAIN_TIMEOUT_MS) {
                break;
            }
            timeout_ms = DUST_HTTP_DRAIN_TIMEOUT_MS - elapsed;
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
            if (remaining == 0u) {
                break;
            }
            continue;
        }
        if ((pfd.revents & (POLLIN | POLLHUP | POLLERR)) == 0) {
            break;
        }
        size_t want = sizeof(buf);
        uint64_t left = cap - drained;
        if (left < (uint64_t)want) {
            want = (size_t)left;
        }
        ssize_t n = recv(fd, buf, want, MSG_DONTWAIT);
        if (n > 0) {
            drained += (uint64_t)n;
            continue;
        }
        if (n == 0) {
            break;
        }
        if (errno == EINTR) {
            continue;
        }
        if (errno == EAGAIN || errno == EWOULDBLOCK) {
            if (remaining == 0u) {
                break;
            }
            continue;
        }
        break;
    }
    close(fd);
}
