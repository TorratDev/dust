#define _POSIX_C_SOURCE 200809L

#include "control_socket.h"

#include <errno.h>
#include <fcntl.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/types.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#ifndef MSG_NOSIGNAL
#define MSG_NOSIGNAL 0
#endif

#define CONTROL_SOCKET_MAX_HANDLES 16
#define CONTROL_SOCKET_MAX_HOST 256

/* 0 = free slot, otherwise fd + 1. Handle is slot + 1. */
static int g_fds[CONTROL_SOCKET_MAX_HANDLES];
static int32_t g_last_error = CONTROL_SOCKET_OK;

static uint32_t effective_timeout(uint32_t timeout_ms) {
    return timeout_ms == 0u ? CONTROL_SOCKET_DEFAULT_TIMEOUT_MS : timeout_ms;
}

static uint64_t monotonic_ms(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) {
        return 0u;
    }
    return (uint64_t)ts.tv_sec * 1000u + (uint64_t)(ts.tv_nsec / 1000000L);
}

/* Returns 1 when the fd is ready/errored, 0 on timeout, -1 on poll failure. */
static int poll_until(int fd, short events, uint64_t deadline_ms) {
    for (;;) {
        uint64_t now = monotonic_ms();
        long long remaining = 0;
        if (deadline_ms > now) {
            uint64_t diff = deadline_ms - now;
            remaining = diff > 60000u ? 60000LL : (long long)diff;
        }
        struct pollfd pfd;
        pfd.fd = fd;
        pfd.events = events;
        pfd.revents = 0;
        int rc = poll(&pfd, 1, (int)remaining);
        if (rc > 0) {
            return 1;
        }
        if (rc == 0) {
            if (monotonic_ms() >= deadline_ms) {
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

static int set_nonblocking_cloexec(int fd) {
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0 || fcntl(fd, F_SETFL, flags | O_NONBLOCK) < 0) {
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
    return 0;
}

static int handle_fd(int32_t handle) {
    if (handle < 1 || handle > CONTROL_SOCKET_MAX_HANDLES) {
        return -1;
    }
    int stored = g_fds[handle - 1];
    if (stored == 0) {
        return -1;
    }
    return stored - 1;
}

static int32_t store_fd(int fd) {
    for (int i = 0; i < CONTROL_SOCKET_MAX_HANDLES; ++i) {
        if (g_fds[i] == 0) {
            g_fds[i] = fd + 1;
            return (int32_t)(i + 1);
        }
    }
    return 0;
}

static int connect_nonblocking(int fd, const struct sockaddr *addr,
                               socklen_t addr_len, uint64_t deadline_ms) {
    for (;;) {
        if (connect(fd, addr, addr_len) == 0) {
            return 0;
        }
        if (errno == EINTR) {
            continue;
        }
        if (errno == EISCONN) {
            return 0;
        }
        if (errno == EINPROGRESS || errno == EALREADY) {
            break;
        }
        return -errno;
    }
    int pr = poll_until(fd, POLLOUT, deadline_ms);
    if (pr == 0) {
        return -ETIMEDOUT;
    }
    if (pr < 0) {
        return -EIO;
    }
    int soerr = 0;
    socklen_t len = sizeof(soerr);
    if (getsockopt(fd, SOL_SOCKET, SO_ERROR, &soerr, &len) != 0) {
        return -errno;
    }
    if (soerr != 0) {
        return -soerr;
    }
    return 0;
}

static bool copy_uds_path(const uint8_t *path, uint64_t len,
                          char out[sizeof(((struct sockaddr_un *)0)->sun_path)]) {
    size_t cap = sizeof(((struct sockaddr_un *)0)->sun_path);
    if (path != NULL && len > 0u) {
        if (memchr(path, '\0', (size_t)len) != NULL || len >= cap) {
            return false;
        }
        memcpy(out, path, (size_t)len);
        out[len] = '\0';
        return true;
    }
    const char *override_path = getenv("DUST_CONTROL_SOCKET");
    if (override_path == NULL || override_path[0] == '\0') {
        return false;
    }
    size_t plen = strlen(override_path);
    if (plen >= cap) {
        return false;
    }
    memcpy(out, override_path, plen + 1u);
    return true;
}

int32_t control_socket_connect_uds(const uint8_t *path, uint64_t len, uint32_t timeout_ms) {
    g_last_error = CONTROL_SOCKET_OK;
    if (path == NULL && len > 0u) {
        g_last_error = CONTROL_SOCKET_ERR_ARGS;
        return 0;
    }
    char socket_path[sizeof(((struct sockaddr_un *)0)->sun_path)];
    if (!copy_uds_path(path, len, socket_path)) {
        g_last_error = CONTROL_SOCKET_ERR_ARGS;
        return 0;
    }
    int fd = socket(AF_UNIX, SOCK_STREAM, 0);
    if (fd < 0) {
        g_last_error = CONTROL_SOCKET_ERR_SOCKET;
        return 0;
    }
    if (set_nonblocking_cloexec(fd) != 0) {
        close(fd);
        g_last_error = CONTROL_SOCKET_ERR_SOCKET;
        return 0;
    }
    struct sockaddr_un addr;
    memset(&addr, 0, sizeof(addr));
    addr.sun_family = AF_UNIX;
    size_t plen = strlen(socket_path);
    memcpy(addr.sun_path, socket_path, plen + 1u);
    socklen_t addr_len = (socklen_t)(offsetof(struct sockaddr_un, sun_path) + plen + 1u);
    uint64_t deadline = monotonic_ms() + (uint64_t)effective_timeout(timeout_ms);
    int rc = connect_nonblocking(fd, (struct sockaddr *)&addr, addr_len, deadline);
    if (rc != 0) {
        close(fd);
        g_last_error = (rc == -ETIMEDOUT) ? CONTROL_SOCKET_ERR_TIMEOUT
                                          : CONTROL_SOCKET_ERR_SOCKET;
        return 0;
    }
    int32_t handle = store_fd(fd);
    if (handle == 0) {
        close(fd);
        g_last_error = CONTROL_SOCKET_ERR_ARGS;
        return 0;
    }
    return handle;
}

int32_t control_socket_connect_tcp(const uint8_t *host, uint64_t host_len,
                                   uint32_t port, uint32_t timeout_ms) {
    g_last_error = CONTROL_SOCKET_OK;
    if (host == NULL || host_len == 0u || host_len >= CONTROL_SOCKET_MAX_HOST
        || memchr(host, '\0', (size_t)host_len) != NULL
        || port == 0u || port > 65535u) {
        g_last_error = CONTROL_SOCKET_ERR_ARGS;
        return 0;
    }
    char host_c[CONTROL_SOCKET_MAX_HOST];
    memcpy(host_c, host, (size_t)host_len);
    host_c[host_len] = '\0';
    char port_c[16];
    int plen = snprintf(port_c, sizeof(port_c), "%u", (unsigned)port);
    if (plen <= 0 || (size_t)plen >= sizeof(port_c)) {
        g_last_error = CONTROL_SOCKET_ERR_ARGS;
        return 0;
    }
    struct addrinfo hints;
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    hints.ai_protocol = IPPROTO_TCP;
    struct addrinfo *results = NULL;
    if (getaddrinfo(host_c, port_c, &hints, &results) != 0 || results == NULL) {
        g_last_error = CONTROL_SOCKET_ERR_SOCKET;
        return 0;
    }
    uint64_t deadline = monotonic_ms() + (uint64_t)effective_timeout(timeout_ms);
    int fd = -1;
    int last_rc = -EIO;
    for (struct addrinfo *ai = results; ai != NULL; ai = ai->ai_next) {
        int candidate = socket(ai->ai_family, ai->ai_socktype, ai->ai_protocol);
        if (candidate < 0) {
            last_rc = -errno;
            continue;
        }
        if (set_nonblocking_cloexec(candidate) != 0) {
            last_rc = -errno;
            close(candidate);
            continue;
        }
        int rc = connect_nonblocking(candidate, ai->ai_addr, ai->ai_addrlen, deadline);
        if (rc == 0) {
            fd = candidate;
            break;
        }
        close(candidate);
        last_rc = rc;
        if (rc == -ETIMEDOUT) {
            break;
        }
    }
    freeaddrinfo(results);
    if (fd < 0) {
        g_last_error = (last_rc == -ETIMEDOUT) ? CONTROL_SOCKET_ERR_TIMEOUT
                                               : CONTROL_SOCKET_ERR_SOCKET;
        return 0;
    }
    int32_t handle = store_fd(fd);
    if (handle == 0) {
        close(fd);
        g_last_error = CONTROL_SOCKET_ERR_ARGS;
        return 0;
    }
    return handle;
}

int64_t control_socket_send(int32_t handle, const uint8_t *data, uint64_t len,
                            uint32_t timeout_ms) {
    int fd = handle_fd(handle);
    if (fd < 0 || (len > 0u && data == NULL)) {
        g_last_error = CONTROL_SOCKET_ERR_ARGS;
        return CONTROL_SOCKET_ERR_ARGS;
    }
    if (len == 0u) {
        g_last_error = CONTROL_SOCKET_OK;
        return 0;
    }
    uint64_t deadline = monotonic_ms() + (uint64_t)effective_timeout(timeout_ms);
    uint64_t off = 0u;
    while (off < len) {
        ssize_t n = send(fd, data + off, (size_t)(len - off), MSG_NOSIGNAL);
        if (n > 0) {
            off += (uint64_t)n;
            continue;
        }
        if (n == 0) {
            g_last_error = CONTROL_SOCKET_ERR_CLOSED;
            return CONTROL_SOCKET_ERR_CLOSED;
        }
        if (errno == EINTR) {
            continue;
        }
        if (errno == EAGAIN || errno == EWOULDBLOCK) {
            int pr = poll_until(fd, POLLOUT, deadline);
            if (pr == 0) {
                g_last_error = CONTROL_SOCKET_ERR_TIMEOUT;
                return CONTROL_SOCKET_ERR_TIMEOUT;
            }
            if (pr < 0) {
                g_last_error = CONTROL_SOCKET_ERR_SOCKET;
                return CONTROL_SOCKET_ERR_SOCKET;
            }
            continue;
        }
        g_last_error = CONTROL_SOCKET_ERR_SOCKET;
        return CONTROL_SOCKET_ERR_SOCKET;
    }
    g_last_error = CONTROL_SOCKET_OK;
    return (int64_t)len;
}

int64_t control_socket_recv_exact(int32_t handle, uint8_t *out, uint64_t cap,
                                  uint32_t timeout_ms) {
    int fd = handle_fd(handle);
    if (fd < 0 || (cap > 0u && out == NULL)) {
        g_last_error = CONTROL_SOCKET_ERR_ARGS;
        return CONTROL_SOCKET_ERR_ARGS;
    }
    if (cap == 0u) {
        g_last_error = CONTROL_SOCKET_OK;
        return 0;
    }
    uint64_t deadline = monotonic_ms() + (uint64_t)effective_timeout(timeout_ms);
    uint64_t off = 0u;
    while (off < cap) {
        ssize_t n = recv(fd, out + off, (size_t)(cap - off), 0);
        if (n > 0) {
            off += (uint64_t)n;
            continue;
        }
        if (n == 0) {
            g_last_error = CONTROL_SOCKET_ERR_CLOSED;
            return CONTROL_SOCKET_ERR_CLOSED;
        }
        if (errno == EINTR) {
            continue;
        }
        if (errno == EAGAIN || errno == EWOULDBLOCK) {
            int pr = poll_until(fd, POLLIN, deadline);
            if (pr == 0) {
                g_last_error = CONTROL_SOCKET_ERR_TIMEOUT;
                return CONTROL_SOCKET_ERR_TIMEOUT;
            }
            if (pr < 0) {
                g_last_error = CONTROL_SOCKET_ERR_SOCKET;
                return CONTROL_SOCKET_ERR_SOCKET;
            }
            continue;
        }
        g_last_error = CONTROL_SOCKET_ERR_SOCKET;
        return CONTROL_SOCKET_ERR_SOCKET;
    }
    g_last_error = CONTROL_SOCKET_OK;
    return (int64_t)cap;
}

int64_t control_socket_recv_line(int32_t handle, uint8_t *out, uint64_t cap,
                                 uint32_t timeout_ms) {
    int fd = handle_fd(handle);
    if (fd < 0 || out == NULL || cap == 0u) {
        g_last_error = CONTROL_SOCKET_ERR_ARGS;
        return CONTROL_SOCKET_ERR_ARGS;
    }
    uint64_t deadline = monotonic_ms() + (uint64_t)effective_timeout(timeout_ms);
    uint64_t off = 0u;
    while (off < cap) {
        uint64_t before = off;
        ssize_t n = recv(fd, out + off, (size_t)(cap - off), 0);
        if (n > 0) {
            off += (uint64_t)n;
            for (uint64_t i = before; i < off; ++i) {
                if (out[i] == (uint8_t)'\n') {
                    g_last_error = CONTROL_SOCKET_OK;
                    return (int64_t)(i + 1u);
                }
            }
            if (off == cap) {
                g_last_error = CONTROL_SOCKET_ERR_TOO_LARGE;
                return CONTROL_SOCKET_ERR_TOO_LARGE;
            }
            continue;
        }
        if (n == 0) {
            g_last_error = CONTROL_SOCKET_ERR_CLOSED;
            return CONTROL_SOCKET_ERR_CLOSED;
        }
        if (errno == EINTR) {
            continue;
        }
        if (errno == EAGAIN || errno == EWOULDBLOCK) {
            int pr = poll_until(fd, POLLIN, deadline);
            if (pr == 0) {
                g_last_error = CONTROL_SOCKET_ERR_TIMEOUT;
                return CONTROL_SOCKET_ERR_TIMEOUT;
            }
            if (pr < 0) {
                g_last_error = CONTROL_SOCKET_ERR_SOCKET;
                return CONTROL_SOCKET_ERR_SOCKET;
            }
            continue;
        }
        g_last_error = CONTROL_SOCKET_ERR_SOCKET;
        return CONTROL_SOCKET_ERR_SOCKET;
    }
    g_last_error = CONTROL_SOCKET_ERR_TOO_LARGE;
    return CONTROL_SOCKET_ERR_TOO_LARGE;
}

static bool find_header_end(const uint8_t *buf, size_t len, size_t *sep_out) {
    if (len < 4u) {
        return false;
    }
    for (size_t i = 0u; i + 3u < len; ++i) {
        if (buf[i] == '\r' && buf[i + 1u] == '\n'
            && buf[i + 2u] == '\r' && buf[i + 3u] == '\n') {
            *sep_out = i;
            return true;
        }
    }
    return false;
}

static bool is_digit_byte(uint8_t b) {
    return b >= (uint8_t)'0' && b <= (uint8_t)'9';
}

static bool is_ows(uint8_t b) {
    return b == (uint8_t)' ' || b == (uint8_t)'\t';
}

static bool header_name_eq(const uint8_t *name, size_t len, const char *want) {
    size_t want_len = strlen(want);
    if (len != want_len) {
        return false;
    }
    for (size_t i = 0u; i < len; ++i) {
        uint8_t b = name[i];
        if (b >= (uint8_t)'A' && b <= (uint8_t)'Z') {
            b = (uint8_t)(b - (uint8_t)'A' + (uint8_t)'a');
        }
        if (b != (uint8_t)want[i]) {
            return false;
        }
    }
    return true;
}

/* Returns 0 on a valid response head, -1 on malformed framing. */
static int parse_response_head(const uint8_t *buf, size_t sep, int *status_out,
                               bool *has_cl_out, uint64_t *cl_out) {
    size_t line_end = sep;
    for (size_t i = 0u; i + 1u < sep; ++i) {
        if (buf[i] == '\r' && buf[i + 1u] == '\n') {
            line_end = i;
            break;
        }
    }
    if (line_end < 5u || memcmp(buf, "HTTP/", 5u) != 0) {
        return -1;
    }
    size_t sp = 0u;
    while (sp < line_end && buf[sp] != (uint8_t)' ') {
        sp++;
    }
    if (sp + 4u > line_end) {
        return -1;
    }
    if (!is_digit_byte(buf[sp + 1u]) || !is_digit_byte(buf[sp + 2u])
        || !is_digit_byte(buf[sp + 3u])) {
        return -1;
    }
    if (sp + 4u < line_end && buf[sp + 4u] != (uint8_t)' ') {
        return -1;
    }
    int status = (int)(buf[sp + 1u] - (uint8_t)'0') * 100
        + (int)(buf[sp + 2u] - (uint8_t)'0') * 10
        + (int)(buf[sp + 3u] - (uint8_t)'0');
    if (status < 100 || status > 599) {
        return -1;
    }

    bool has_cl = false;
    uint64_t cl = 0u;
    size_t pos = line_end + 2u;
    while (pos < sep) {
        size_t next = sep;
        for (size_t i = pos; i + 1u < sep; ++i) {
            if (buf[i] == '\r' && buf[i + 1u] == '\n') {
                next = i;
                break;
            }
        }
        const uint8_t *colon = memchr(buf + pos, ':', next - pos);
        if (colon == NULL) {
            return -1;
        }
        size_t colon_idx = (size_t)(colon - buf);
        size_t name_start = pos;
        size_t name_end = colon_idx;
        while (name_start < name_end && is_ows(buf[name_start])) {
            name_start++;
        }
        while (name_end > name_start && is_ows(buf[name_end - 1u])) {
            name_end--;
        }
        if (name_end == name_start) {
            return -1;
        }
        size_t value_start = colon_idx + 1u;
        size_t value_end = next;
        while (value_start < value_end && is_ows(buf[value_start])) {
            value_start++;
        }
        while (value_end > value_start && is_ows(buf[value_end - 1u])) {
            value_end--;
        }
        if (header_name_eq(buf + name_start, name_end - name_start, "content-length")) {
            if (value_end == value_start) {
                return -1;
            }
            uint64_t value = 0u;
            for (size_t i = value_start; i < value_end; ++i) {
                if (!is_digit_byte(buf[i])) {
                    return -1;
                }
                uint64_t digit = (uint64_t)(buf[i] - (uint8_t)'0');
                if (value > (UINT64_MAX - digit) / 10u) {
                    return -1;
                }
                value = value * 10u + digit;
            }
            if (has_cl && cl != value) {
                return -1;
            }
            has_cl = true;
            cl = value;
        }
        if (next >= sep) {
            break;
        }
        pos = next + 2u;
    }
    *status_out = status;
    *has_cl_out = has_cl;
    *cl_out = cl;
    return 0;
}

int64_t control_socket_recv_http(int32_t handle, uint8_t *out, uint64_t cap,
                                 uint32_t timeout_ms) {
    int fd = handle_fd(handle);
    if (fd < 0 || out == NULL || cap == 0u) {
        g_last_error = CONTROL_SOCKET_ERR_ARGS;
        return CONTROL_SOCKET_ERR_ARGS;
    }
    uint64_t deadline = monotonic_ms() + (uint64_t)effective_timeout(timeout_ms);
    uint64_t off = 0u;
    bool have_head = false;
    bool eof_body = false;
    uint64_t expected = 0u;

    for (;;) {
        if (off == cap) {
            g_last_error = CONTROL_SOCKET_ERR_TOO_LARGE;
            return CONTROL_SOCKET_ERR_TOO_LARGE;
        }
        ssize_t n = recv(fd, out + off, (size_t)(cap - off), 0);
        if (n > 0) {
            off += (uint64_t)n;
            if (!have_head) {
                size_t sep = 0u;
                if (find_header_end(out, (size_t)off, &sep)) {
                    int status = 0;
                    bool has_cl = false;
                    uint64_t cl = 0u;
                    if (parse_response_head(out, sep, &status, &has_cl, &cl) != 0) {
                        g_last_error = CONTROL_SOCKET_ERR_PROTOCOL;
                        return CONTROL_SOCKET_ERR_PROTOCOL;
                    }
                    uint64_t body_start = (uint64_t)sep + 4u;
                    have_head = true;
                    bool no_body = (status >= 100 && status < 200)
                        || status == 204 || status == 304;
                    if (no_body) {
                        g_last_error = CONTROL_SOCKET_OK;
                        return (int64_t)body_start;
                    }
                    if (has_cl) {
                        if (cl > UINT64_MAX - body_start) {
                            g_last_error = CONTROL_SOCKET_ERR_PROTOCOL;
                            return CONTROL_SOCKET_ERR_PROTOCOL;
                        }
                        expected = body_start + cl;
                        if (expected > cap) {
                            g_last_error = CONTROL_SOCKET_ERR_TOO_LARGE;
                            return CONTROL_SOCKET_ERR_TOO_LARGE;
                        }
                        if (off >= expected) {
                            g_last_error = CONTROL_SOCKET_OK;
                            return (int64_t)expected;
                        }
                    } else {
                        eof_body = true;
                    }
                }
            } else if (expected > 0u && off >= expected) {
                g_last_error = CONTROL_SOCKET_OK;
                return (int64_t)expected;
            }
            continue;
        }
        if (n == 0) {
            if (have_head && eof_body) {
                g_last_error = CONTROL_SOCKET_OK;
                return (int64_t)off;
            }
            g_last_error = CONTROL_SOCKET_ERR_CLOSED;
            return CONTROL_SOCKET_ERR_CLOSED;
        }
        if (errno == EINTR) {
            continue;
        }
        if (errno == EAGAIN || errno == EWOULDBLOCK) {
            int pr = poll_until(fd, POLLIN, deadline);
            if (pr == 0) {
                g_last_error = CONTROL_SOCKET_ERR_TIMEOUT;
                return CONTROL_SOCKET_ERR_TIMEOUT;
            }
            if (pr < 0) {
                g_last_error = CONTROL_SOCKET_ERR_SOCKET;
                return CONTROL_SOCKET_ERR_SOCKET;
            }
            continue;
        }
        g_last_error = CONTROL_SOCKET_ERR_SOCKET;
        return CONTROL_SOCKET_ERR_SOCKET;
    }
}

void control_socket_close(int32_t handle) {
    if (handle < 1 || handle > CONTROL_SOCKET_MAX_HANDLES) {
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

int32_t control_socket_last_error(void) {
    return g_last_error;
}
