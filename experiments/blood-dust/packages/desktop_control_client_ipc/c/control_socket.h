#ifndef DUST_CONTROL_SOCKET_H
#define DUST_CONTROL_SOCKET_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Result codes shared with the Blood wrappers. */
#define CONTROL_SOCKET_OK 0
#define CONTROL_SOCKET_ERR_ARGS -1
#define CONTROL_SOCKET_ERR_TIMEOUT -2
#define CONTROL_SOCKET_ERR_CLOSED -3
#define CONTROL_SOCKET_ERR_SOCKET -4
#define CONTROL_SOCKET_ERR_TOO_LARGE -5
#define CONTROL_SOCKET_ERR_PROTOCOL -6

/* Must match Blood DEFAULT_TIMEOUT_MS (30s for large inline save_state). */
#define CONTROL_SOCKET_DEFAULT_TIMEOUT_MS 30000u

/*
 * Connects to a Unix-domain socket. When path/len is empty, uses
 * DUST_CONTROL_SOCKET; otherwise the explicit path wins.
 * Returns a positive handle on success, 0 on failure (see last_error).
 */
int32_t control_socket_connect_uds(const uint8_t *path, uint64_t len, uint32_t timeout_ms);

/* Connects to a TCP host:port (IPv4 or IPv6) within timeout_ms. */
int32_t control_socket_connect_tcp(const uint8_t *host, uint64_t host_len, uint32_t port, uint32_t timeout_ms);

/* Sends the whole buffer; returns len or a negative error code. */
int64_t control_socket_send(int32_t handle, const uint8_t *data, uint64_t len, uint32_t timeout_ms);

/* Receives exactly cap bytes; returns cap or a negative error code. */
int64_t control_socket_recv_exact(int32_t handle, uint8_t *out, uint64_t cap, uint32_t timeout_ms);

/*
 * Receives one newline-terminated line, including the newline. Returns the
 * byte count or a negative error code. One line per connection: bytes after
 * the newline are not buffered for a later call.
 */
int64_t control_socket_recv_line(int32_t handle, uint8_t *out, uint64_t cap, uint32_t timeout_ms);

/*
 * Receives one HTTP/1.x response: reads headers, honors Content-Length and
 * bodyless status codes (204/304/1xx), and falls back to reading until EOF
 * when no Content-Length is present. Returns response byte count or a
 * negative error code. No JSON parsing happens in C.
 */
int64_t control_socket_recv_http(int32_t handle, uint8_t *out, uint64_t cap, uint32_t timeout_ms);

/* Closes the handle; invalid or already-closed handles are ignored. */
void control_socket_close(int32_t handle);

/* Last error code from connect/send/recv (0 after success). */
int32_t control_socket_last_error(void);

#ifdef __cplusplus
}
#endif

#endif
