#define _POSIX_C_SOURCE 200809L

#include "control_socket.h"

#include <arpa/inet.h>
#include <errno.h>
#include <netinet/in.h>
#include <pthread.h>
#include <signal.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>

#ifndef MSG_NOSIGNAL
#define MSG_NOSIGNAL 0
#endif

#define CHECK(cond)                                                          \
    do {                                                                     \
        if (!(cond)) {                                                       \
            fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);  \
            return 1;                                                        \
        }                                                                    \
    } while (0)

enum job_kind {
    JOB_VERIFY_SEND,
    JOB_HOLD,
    JOB_CLOSE_NOW,
    JOB_SLOW_SINK
};

struct server_job {
    int listen_fd;
    enum job_kind kind;
    const uint8_t *expect;
    size_t expect_len;
    const uint8_t *response;
    size_t response_len;
    size_t frags[8];
    size_t frag_count;
    unsigned int hold_ms;
    size_t slow_bytes;
    int status;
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

static int make_uds_listen(const char *path) {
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
    memcpy(addr.sun_path, path, strlen(path) + 1u);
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

static int make_tcp_listen(uint16_t *port_out) {
    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) {
        return -1;
    }
    int one = 1;
    if (setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one)) != 0) {
        close(fd);
        return -1;
    }
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    addr.sin_port = 0;
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        close(fd);
        return -1;
    }
    if (listen(fd, 4) != 0) {
        close(fd);
        return -1;
    }
    socklen_t len = sizeof(addr);
    if (getsockname(fd, (struct sockaddr *)&addr, &len) != 0) {
        close(fd);
        return -1;
    }
    *port_out = ntohs(addr.sin_port);
    return fd;
}

static int accept_retry(int listen_fd) {
    for (;;) {
        int fd = accept(listen_fd, NULL, NULL);
        if (fd >= 0) {
            return fd;
        }
        if (errno == EINTR) {
            continue;
        }
        return -1;
    }
}

static int send_all_fd(int fd, const uint8_t *data, size_t len) {
    size_t off = 0u;
    while (off < len) {
        ssize_t n = send(fd, data + off, len - off, MSG_NOSIGNAL);
        if (n > 0) {
            off += (size_t)n;
            continue;
        }
        if (n < 0 && errno == EINTR) {
            continue;
        }
        return -1;
    }
    return 0;
}

static int read_exact_fd(int fd, uint8_t *buf, size_t len) {
    size_t off = 0u;
    while (off < len) {
        ssize_t n = read(fd, buf + off, len - off);
        if (n > 0) {
            off += (size_t)n;
            continue;
        }
        if (n < 0 && errno == EINTR) {
            continue;
        }
        return -1;
    }
    return 0;
}

static int send_fragments(int fd, const struct server_job *job) {
    size_t off = 0u;
    if (job->frag_count == 0u) {
        return send_all_fd(fd, job->response, job->response_len);
    }
    for (size_t i = 0u; i < job->frag_count; ++i) {
        size_t chunk = job->frags[i];
        if (chunk > job->response_len - off) {
            return -1;
        }
        if (chunk > 0u && send_all_fd(fd, job->response + off, chunk) != 0) {
            return -1;
        }
        off += chunk;
        if (i + 1u < job->frag_count) {
            sleep_ms(10u);
        }
    }
    return off == job->response_len ? 0 : -1;
}

static void *server_thread(void *arg) {
    struct server_job *job = (struct server_job *)arg;
    int client = accept_retry(job->listen_fd);
    if (client < 0) {
        job->status = 1;
        return NULL;
    }
    int status = 0;
    if (job->kind == JOB_VERIFY_SEND) {
        uint8_t buf[2048];
        if (job->expect_len > sizeof(buf)) {
            status = 1;
        } else if (read_exact_fd(client, buf, job->expect_len) != 0) {
            status = 1;
        } else if (memcmp(buf, job->expect, job->expect_len) != 0) {
            status = 1;
        }
        if (status == 0 && send_fragments(client, job) != 0) {
            status = 1;
        }
    } else if (job->kind == JOB_HOLD) {
        sleep_ms(job->hold_ms);
    } else if (job->kind == JOB_CLOSE_NOW) {
        /* Close immediately to exercise EOF handling. */
    } else if (job->kind == JOB_SLOW_SINK) {
        uint8_t buf[8192];
        size_t off = 0u;
        while (off < job->slow_bytes) {
            size_t want = job->slow_bytes - off;
            if (want > sizeof(buf)) {
                want = sizeof(buf);
            }
            ssize_t n = read(client, buf, want);
            if (n > 0) {
                for (size_t i = 0u; i < (size_t)n; ++i) {
                    uint8_t expected = (uint8_t)(((off + i) * 31u + 7u) & 0xffu);
                    if (buf[i] != expected) {
                        status = 1;
                        break;
                    }
                }
                if (status != 0) {
                    break;
                }
                off += (size_t)n;
                sleep_ms(1u);
                continue;
            }
            if (n < 0 && errno == EINTR) {
                continue;
            }
            status = 1;
            break;
        }
    }
    close(client);
    job->status = status;
    return NULL;
}

static int start_job(struct server_job *job, int listen_fd, pthread_t *thread) {
    job->listen_fd = listen_fd;
    job->status = 1;
    return pthread_create(thread, NULL, server_thread, job);
}

static int finish_job(pthread_t thread, int listen_fd, const struct server_job *job) {
    void *ret = NULL;
    int rc = pthread_join(thread, &ret);
    if (listen_fd >= 0) {
        close(listen_fd);
    }
    return (rc != 0 || ret != NULL || job->status != 0) ? -1 : 0;
}

static void init_job(struct server_job *job, enum job_kind kind) {
    memset(job, 0, sizeof(*job));
    job->kind = kind;
    job->listen_fd = -1;
    job->status = 1;
}

static int test_uds_line_and_env(const char *dir) {
    char path[256];
    struct server_job job;
    pthread_t thread;
    init_job(&job, JOB_VERIFY_SEND);
    const char *request = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"status\"}\n";
    const char *response = "{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ok\":true}}\n";
    size_t rlen = strlen(response);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = (const uint8_t *)response;
    job.response_len = rlen;
    job.frag_count = 3u;
    job.frags[0] = 5u;
    job.frags[1] = 7u;
    job.frags[2] = rlen - 12u;
    CHECK(join_path(path, sizeof(path), dir, "line.sock") == 0);
    int listen_fd = make_uds_listen(path);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    CHECK(setenv("DUST_CONTROL_SOCKET", path, 1) == 0);
    int32_t handle = control_socket_connect_uds(NULL, 0u, 500u);
    CHECK(handle > 0);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_OK);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    uint8_t out[256];
    memset(out, 0, sizeof(out));
    CHECK(control_socket_recv_line(handle, out, sizeof(out), 500u) == (int64_t)rlen);
    CHECK(memcmp(out, response, rlen) == 0);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_OK);
    control_socket_close(handle);
    control_socket_close(handle);
    CHECK(control_socket_send(handle, (const uint8_t *)"x", 1u, 10u) == CONTROL_SOCKET_ERR_ARGS);
    CHECK(finish_job(thread, listen_fd, &job) == 0);
    unlink(path);

    /* Explicit path wins over a broken env override. */
    init_job(&job, JOB_VERIFY_SEND);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = (const uint8_t *)response;
    job.response_len = rlen;
    job.frag_count = 1u;
    job.frags[0] = rlen;
    char missing[256];
    CHECK(join_path(missing, sizeof(missing), dir, "missing.sock") == 0);
    CHECK(setenv("DUST_CONTROL_SOCKET", missing, 1) == 0);
    listen_fd = make_uds_listen(path);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    handle = control_socket_connect_uds((const uint8_t *)path, strlen(path), 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    memset(out, 0, sizeof(out));
    CHECK(control_socket_recv_line(handle, out, sizeof(out), 500u) == (int64_t)rlen);
    CHECK(memcmp(out, response, rlen) == 0);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);
    unlink(path);
    unsetenv("DUST_CONTROL_SOCKET");
    return 0;
}

static int test_uds_exact_and_close(const char *dir) {
    char path[256];
    struct server_job job;
    pthread_t thread;
    uint8_t reply[10];
    for (size_t i = 0u; i < sizeof(reply); ++i) {
        reply[i] = (uint8_t)((i + 1u) * 10u);
    }
    const char *request = "abcdef";
    init_job(&job, JOB_VERIFY_SEND);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = reply;
    job.response_len = sizeof(reply);
    job.frag_count = 3u;
    job.frags[0] = 3u;
    job.frags[1] = 4u;
    job.frags[2] = 3u;
    CHECK(join_path(path, sizeof(path), dir, "exact.sock") == 0);
    int listen_fd = make_uds_listen(path);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    int32_t handle = control_socket_connect_uds((const uint8_t *)path, strlen(path), 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    uint8_t out[10];
    memset(out, 0, sizeof(out));
    CHECK(control_socket_recv_exact(handle, out, sizeof(out), 500u) == (int64_t)sizeof(out));
    CHECK(memcmp(out, reply, sizeof(reply)) == 0);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);
    unlink(path);

    /* Peer closes immediately -> CLOSED and timeout error code. */
    init_job(&job, JOB_CLOSE_NOW);
    listen_fd = make_uds_listen(path);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    handle = control_socket_connect_uds((const uint8_t *)path, strlen(path), 500u);
    CHECK(handle > 0);
    uint8_t tiny[4];
    CHECK(control_socket_recv_exact(handle, tiny, sizeof(tiny), 500u)
          == CONTROL_SOCKET_ERR_CLOSED);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_ERR_CLOSED);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);
    unlink(path);

    /* Partial response followed by close -> CLOSED. */
    const char *partial = "hi";
    init_job(&job, JOB_VERIFY_SEND);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = (const uint8_t *)partial;
    job.response_len = 2u;
    job.frag_count = 1u;
    job.frags[0] = 2u;
    listen_fd = make_uds_listen(path);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    handle = control_socket_connect_uds((const uint8_t *)path, strlen(path), 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    CHECK(control_socket_recv_exact(handle, tiny, sizeof(tiny), 500u)
          == CONTROL_SOCKET_ERR_CLOSED);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);
    unlink(path);
    return 0;
}

static int test_uds_timeout_and_slow_send(const char *dir) {
    char path[256];
    struct server_job job;
    pthread_t thread;
    CHECK(join_path(path, sizeof(path), dir, "hold.sock") == 0);
    init_job(&job, JOB_HOLD);
    job.hold_ms = 200u;
    int listen_fd = make_uds_listen(path);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    int32_t handle = control_socket_connect_uds((const uint8_t *)path, strlen(path), 500u);
    CHECK(handle > 0);
    uint8_t buf[4];
    uint64_t start = monotonic_ms();
    CHECK(control_socket_recv_line(handle, buf, sizeof(buf), 100u)
          == CONTROL_SOCKET_ERR_TIMEOUT);
    uint64_t elapsed = monotonic_ms() - start;
    CHECK(elapsed >= 80u && elapsed < 1000u);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_ERR_TIMEOUT);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);
    unlink(path);

    /* Large write against a slow reader exercises partial writes/EAGAIN. */
    size_t big_len = 1024u * 1024u;
    uint8_t *big = (uint8_t *)malloc(big_len);
    CHECK(big != NULL);
    for (size_t i = 0u; i < big_len; ++i) {
        big[i] = (uint8_t)((i * 31u + 7u) & 0xffu);
    }
    init_job(&job, JOB_SLOW_SINK);
    job.slow_bytes = big_len;
    listen_fd = make_uds_listen(path);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    handle = control_socket_connect_uds((const uint8_t *)path, strlen(path), 500u);
    CHECK(handle > 0);
    start = monotonic_ms();
    CHECK(control_socket_send(handle, big, big_len, 3000u) == (int64_t)big_len);
    elapsed = monotonic_ms() - start;
    CHECK(elapsed < 3000u);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_OK);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);
    unlink(path);
    free(big);
    return 0;
}

static int test_uds_line_cap_boundaries(const char *dir) {
    char path[256];
    struct server_job job;
    pthread_t thread;
    const char *request = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"status\"}\n";

    /* Fragmented line that fits exactly in the caller buffer succeeds. */
    const char *exact = "hello\n";
    init_job(&job, JOB_VERIFY_SEND);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = (const uint8_t *)exact;
    job.response_len = strlen(exact);
    job.frag_count = 2u;
    job.frags[0] = 2u;
    job.frags[1] = job.response_len - 2u;
    CHECK(join_path(path, sizeof(path), dir, "cap.sock") == 0);
    int listen_fd = make_uds_listen(path);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    int32_t handle = control_socket_connect_uds((const uint8_t *)path, strlen(path), 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    uint8_t out[6];
    memset(out, 0, sizeof(out));
    CHECK(control_socket_recv_line(handle, out, sizeof(out), 500u) == (int64_t)strlen(exact));
    CHECK(memcmp(out, exact, strlen(exact)) == 0);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_OK);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);
    unlink(path);

    /* Line longer than the caller buffer -> TOO_LARGE. */
    const char *too_long = "0123456789\n";
    init_job(&job, JOB_VERIFY_SEND);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = (const uint8_t *)too_long;
    job.response_len = strlen(too_long);
    job.frag_count = 1u;
    job.frags[0] = job.response_len;
    listen_fd = make_uds_listen(path);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    handle = control_socket_connect_uds((const uint8_t *)path, strlen(path), 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    uint8_t small[8];
    CHECK(control_socket_recv_line(handle, small, sizeof(small), 500u)
          == CONTROL_SOCKET_ERR_TOO_LARGE);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_ERR_TOO_LARGE);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);
    unlink(path);
    return 0;
}

static int test_tcp_http(const char *dir) {
    (void)dir;
    /* Connect failure to a closed loopback port. */
    uint16_t closed_port = 0u;
    int probe = make_tcp_listen(&closed_port);
    CHECK(probe >= 0);
    close(probe);
    CHECK(control_socket_connect_tcp((const uint8_t *)"127.0.0.1", 9u, closed_port, 500u) == 0);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_ERR_SOCKET);
    CHECK(control_socket_connect_tcp((const uint8_t *)"127.0.0.1", 9u, 0u, 500u) == 0);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_ERR_ARGS);

    struct server_job job;
    pthread_t thread;
    const char *request =
        "POST /rpc HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
    char response[256];
    const char *body = "{\"ok\":true}";
    int written = snprintf(response, sizeof(response),
                           "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n"
                           "Content-Length: %lu\r\nConnection: close\r\n\r\n%s",
                           (unsigned long)strlen(body), body);
    CHECK(written > 0 && (size_t)written < sizeof(response));
    size_t resp_len = strlen(response);

    /* Content-Length response, fragmented across packets. */
    uint16_t port = 0u;
    init_job(&job, JOB_VERIFY_SEND);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = (const uint8_t *)response;
    job.response_len = resp_len;
    job.frag_count = 3u;
    job.frags[0] = 5u;
    job.frags[1] = 17u;
    job.frags[2] = resp_len - 22u;
    int listen_fd = make_tcp_listen(&port);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    int32_t handle = control_socket_connect_tcp((const uint8_t *)"127.0.0.1", 9u, port, 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    uint8_t out[512];
    memset(out, 0, sizeof(out));
    CHECK(control_socket_recv_http(handle, out, sizeof(out), 500u) == (int64_t)resp_len);
    CHECK(memcmp(out, response, resp_len) == 0);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_OK);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);

    /* 204 No Content without Content-Length completes at header end. */
    const char *no_content =
        "HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n";
    init_job(&job, JOB_VERIFY_SEND);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = (const uint8_t *)no_content;
    job.response_len = strlen(no_content);
    job.frag_count = 2u;
    job.frags[0] = 9u;
    job.frags[1] = job.response_len - 9u;
    listen_fd = make_tcp_listen(&port);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    handle = control_socket_connect_tcp((const uint8_t *)"127.0.0.1", 9u, port, 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    memset(out, 0, sizeof(out));
    CHECK(control_socket_recv_http(handle, out, sizeof(out), 500u)
          == (int64_t)strlen(no_content));
    CHECK(memcmp(out, no_content, strlen(no_content)) == 0);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);

    /* Response without Content-Length reads until EOF. */
    const char *eof_body = "data: {\"frames\":1}\n\n";
    char eof_response[256];
    written = snprintf(eof_response, sizeof(eof_response),
                       "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n"
                       "Connection: close\r\n\r\n%s",
                       eof_body);
    CHECK(written > 0 && (size_t)written < sizeof(eof_response));
    size_t eof_len = strlen(eof_response);
    init_job(&job, JOB_VERIFY_SEND);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = (const uint8_t *)eof_response;
    job.response_len = eof_len;
    job.frag_count = 2u;
    job.frags[0] = 20u;
    job.frags[1] = eof_len - 20u;
    listen_fd = make_tcp_listen(&port);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    handle = control_socket_connect_tcp((const uint8_t *)"127.0.0.1", 9u, port, 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    memset(out, 0, sizeof(out));
    CHECK(control_socket_recv_http(handle, out, sizeof(out), 500u) == (int64_t)eof_len);
    CHECK(memcmp(out, eof_response, eof_len) == 0);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);

    /* Incomplete Content-Length body followed by close -> CLOSED. */
    const char *short_body = "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhi";
    init_job(&job, JOB_VERIFY_SEND);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = (const uint8_t *)short_body;
    job.response_len = strlen(short_body);
    job.frag_count = 1u;
    job.frags[0] = job.response_len;
    listen_fd = make_tcp_listen(&port);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    handle = control_socket_connect_tcp((const uint8_t *)"127.0.0.1", 9u, port, 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    CHECK(control_socket_recv_http(handle, out, sizeof(out), 500u)
          == CONTROL_SOCKET_ERR_CLOSED);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);

    /* Malformed Content-Length header -> PROTOCOL. */
    const char *bad_cl = "HTTP/1.1 200 OK\r\nContent-Length: nope\r\n\r\n";
    init_job(&job, JOB_VERIFY_SEND);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = (const uint8_t *)bad_cl;
    job.response_len = strlen(bad_cl);
    job.frag_count = 1u;
    job.frags[0] = job.response_len;
    listen_fd = make_tcp_listen(&port);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    handle = control_socket_connect_tcp((const uint8_t *)"127.0.0.1", 9u, port, 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    CHECK(control_socket_recv_http(handle, out, sizeof(out), 500u)
          == CONTROL_SOCKET_ERR_PROTOCOL);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);

    /* Content-Length larger than caller cap -> TOO_LARGE. */
    const char *too_large = "HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n";
    init_job(&job, JOB_VERIFY_SEND);
    job.expect = (const uint8_t *)request;
    job.expect_len = strlen(request);
    job.response = (const uint8_t *)too_large;
    job.response_len = strlen(too_large);
    job.frag_count = 1u;
    job.frags[0] = job.response_len;
    listen_fd = make_tcp_listen(&port);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    handle = control_socket_connect_tcp((const uint8_t *)"127.0.0.1", 9u, port, 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    uint8_t small[64];
    CHECK(control_socket_recv_http(handle, small, sizeof(small), 500u)
          == CONTROL_SOCKET_ERR_TOO_LARGE);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_ERR_TOO_LARGE);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);

    /* HTTP receive timeout. */
    init_job(&job, JOB_HOLD);
    job.hold_ms = 200u;
    listen_fd = make_tcp_listen(&port);
    CHECK(listen_fd >= 0);
    CHECK(start_job(&job, listen_fd, &thread) == 0);
    handle = control_socket_connect_tcp((const uint8_t *)"127.0.0.1", 9u, port, 500u);
    CHECK(handle > 0);
    CHECK(control_socket_send(handle, (const uint8_t *)request, strlen(request), 500u)
          == (int64_t)strlen(request));
    uint64_t start = monotonic_ms();
    CHECK(control_socket_recv_http(handle, out, sizeof(out), 100u)
          == CONTROL_SOCKET_ERR_TIMEOUT);
    uint64_t elapsed = monotonic_ms() - start;
    CHECK(elapsed >= 80u && elapsed < 1000u);
    CHECK(control_socket_last_error() == CONTROL_SOCKET_ERR_TIMEOUT);
    control_socket_close(handle);
    CHECK(finish_job(thread, listen_fd, &job) == 0);
    return 0;
}

int main(void) {
    signal(SIGPIPE, SIG_IGN);
    char dir[] = "/tmp/dust_control_socket_XXXXXX";
    if (mkdtemp(dir) == NULL) {
        fprintf(stderr, "FAIL: mkdtemp\n");
        return 1;
    }
    char missing[256];
    if (join_path(missing, sizeof(missing), dir, "missing.sock") == 0) {
        unsetenv("DUST_CONTROL_SOCKET");
        if (control_socket_connect_uds((const uint8_t *)missing, strlen(missing), 100u) != 0
            || control_socket_last_error() != CONTROL_SOCKET_ERR_SOCKET) {
            fprintf(stderr, "FAIL: missing UDS connect\n");
            return 1;
        }
    }

    if (test_uds_line_and_env(dir) != 0) {
        return 1;
    }
    if (test_uds_exact_and_close(dir) != 0) {
        return 1;
    }
    if (test_uds_timeout_and_slow_send(dir) != 0) {
        return 1;
    }
    if (test_uds_line_cap_boundaries(dir) != 0) {
        return 1;
    }
    if (test_tcp_http(dir) != 0) {
        return 1;
    }
    rmdir(dir);
    printf("desktop_control_client_ipc C smoke OK\n");
    return 0;
}
