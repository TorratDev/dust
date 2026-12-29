# desktop_control_client_ipc

Native socket transport host for `desktop_control_client`. It connects Blood
clients to the real `dust_desktop_control` daemon over an AF_UNIX JSON-RPC
socket or loopback HTTP/1.1, while keeping all JSON, JSON-RPC, HTTP and SSE
parsing in the pure `desktop_control_client` package.

## Layers

1. **C shim (`c/control_socket.c`)** — nonblocking AF_UNIX/TCP connect, send,
   receive-exact, receive-line and receive-HTTP with poll timeouts and
   EINTR-safe loops. HTTP receive honors `Content-Length`, bodyless status
   codes (`204`/`304`/`1xx`), and falls back to reading until EOF when no
   `Content-Length` is present. No JSON parsing happens in C.
2. **FFI and transport service (`src/ipc.blood`)** — `ControlSocketHost` maps
   the C symbols, `ControlTransport` is the injectable transport service, and
   `HostTransport` wires it to the live C shim. Empty UDS paths resolve to
   `DUST_CONTROL_SOCKET` inside the C shim; an explicit path wins.
3. **High-level adapters (`src/transport.blood`)** — request builders and
   response parsers come from `desktop_control_client`.

## Usage

```blood
provide { ControlSocketHost } {
    provide { HostTransport } {
        // UDS JSON-RPC: request/response line, trailing newline removed.
        let reply: Result<str, str> = send_rpc_line("/run/dust/control.sock", request_json)

        // HTTP: POST /rpc, GET /health, GET /events.
        let rpc: Result<str, str> = http_rpc("127.0.0.1", 8080u32, request_json)
        let health: Result<str, str> = http_health("127.0.0.1", 8080u32)
        let events: Result<Vec<str>, str> = http_events("127.0.0.1", 8080u32)

        // Raw HTTP exchange and pure response validation helpers.
        let response = http_exchange("127.0.0.1", 8080u32, request_text)
        let decoded = validate_rpc_response(reply_json)
    }
}
```

`send_rpc_line(path, request_json)` returns `Result<response_json, str>`. It
rejects empty requests or raw newlines, validates the reply with
`desktop_control_client.decode_response`, and returns valid JSON-RPC error
envelopes as `Ok` so callers can inspect `RpcResponse.error`.

`http_rpc(host, port, request_json)` uses
`desktop_control_client.http_rpc_request`, parses the reply with
`parse_http_response`, rejects non-2xx statuses (returning the body in the
error), returns `Ok("")` for `204 No Content`, and validates non-empty body
JSON-RPC with `decode_response`.

`http_health` returns the `/health` JSON body. `http_events` parses `/events`
bodies with `desktop_control_client.parse_sse_events` and returns the `data:`
payloads.

`http_exchange` sends a raw HTTP request and parses the response. If the send
fails with `ERR_SOCKET` or `ERR_CLOSED`, it attempts one `recv_http` before
closing so a server-queued response (such as `HTTP 413 Payload Too Large`) is
returned through the normal status/body path; if that fallback receive or
parse fails, the original send error is returned. Timeout, argument and other
send errors return immediately.

Low-level wrappers exposed on `ControlTransport`: `open_uds`, `open_tcp`,
`send_bytes`, `read_line`, `read_exact`, `read_http`, `close_handle`,
`last_error_code`, plus error-code constants (`ERR_ARGS`, `ERR_TIMEOUT`,
`ERR_CLOSED`, `ERR_SOCKET`, `ERR_TOO_LARGE`, `ERR_PROTOCOL`).

## Tests

Blood tests (11 total) use `FakeTransport` (no sockets) for request framing,
response validation, HTTP status/body handling, SSE parsing and failure paths:

```sh
BLOOD_TOOLCHAIN=local \
BLOOD_STD_STORE=/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store \
/tmp/opencode/bloodtc/.toolchain/0.0.26/blood check .
BLOOD_TOOLCHAIN=local \
BLOOD_STD_STORE=/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store \
/tmp/opencode/bloodtc/.toolchain/0.0.26/blood test .
BLOOD_TOOLCHAIN=local \
BLOOD_STD_STORE=/tmp/opencode/bloodtc/.toolchain/0.0.26/std-store \
/tmp/opencode/bloodtc/.toolchain/0.0.26/blood lint .
```

C smoke test remains valid and uses pthreads with fake AF_UNIX and loopback TCP
servers covering connect failure, timeouts, fragmented reads/writes, line/exact
receive, `Content-Length`, `204`, EOF fallback, malformed framing and close:

```sh
CC=cc bash build.sh
CC=clang bash build.sh
```

## Limits

- Handles are process-local slots (max 16) and `last_error` is global, not
  thread-local; use one request at a time per client thread.
- `recv_line` is one line per connection: bytes after the newline are not
  buffered for a later call. `send_rpc_line` opens and closes one connection
  per request; persistent UDS sessions are not implemented.
- No TLS, Unix sockets only for JSON-RPC, loopback/host TCP for HTTP. MCP
  stdio transport (fd 0/1) is intentionally not wrapped here.
- Response buffers are fixed at 16 MiB (`MAX_LINE_BYTES`,
  `MAX_HTTP_RESPONSE_BYTES`); larger daemon replies return an error instead of
  truncating.
- Connect/send/receive timeout defaults to 30 s (`DEFAULT_TIMEOUT_MS`,
  `CONTROL_SOCKET_DEFAULT_TIMEOUT_MS`) so large inline `save_state` responses
  can complete under load; low-level wrappers accept an explicit `timeout_ms`
  (pass `0` to use the C default).
