#!/usr/bin/env python3
"""End-to-end GDB RSP smoke test for dust_desktop_gdb (--stdio and --port)."""

import os
import select
import socket
import subprocess
import sys
import time


def encode_packet(payload):
    if isinstance(payload, str):
        payload = payload.encode("ascii")
    wire = bytearray()
    for b in payload:
        if b in (0x24, 0x23, 0x7D, 0x2A):
            wire.extend((0x7D, b ^ 0x20))
        else:
            wire.append(b)
    checksum = sum(wire) & 0xFF
    return b"$" + bytes(wire) + b"#" + f"{checksum:02x}".encode("ascii")


def decode_packet(frame):
    assert frame.startswith(b"$") and frame[-3:-2] == b"#", frame
    wire = frame[1:-3]
    expected = int(frame[-2:], 16)
    assert (sum(wire) & 0xFF) == expected, (frame, expected)
    out = bytearray()
    i = 0
    while i < len(wire):
        b = wire[i]
        i += 1
        if b == 0x7D:
            assert i < len(wire), frame
            out.append(wire[i] ^ 0x20)
            i += 1
        else:
            out.append(b)
    return bytes(out)


class SocketTransport:
    def __init__(self, sock, timeout=10.0):
        self.sock = sock
        self.timeout = timeout

    def send(self, data):
        self.sock.sendall(data)

    def recv(self):
        self.sock.settimeout(self.timeout)
        try:
            return self.sock.recv(4096)
        except socket.timeout as exc:
            raise TimeoutError("socket read timed out") from exc


class FdTransport:
    def __init__(self, out_fd, in_fd, timeout=10.0):
        self.out_fd = out_fd
        self.in_fd = in_fd
        self.timeout = timeout

    def send(self, data):
        view = memoryview(data)
        while view:
            n = os.write(self.out_fd, view)
            if n <= 0:
                raise AssertionError("stdio write failed")
            view = view[n:]

    def recv(self):
        ready, _, _ = select.select([self.in_fd], [], [], self.timeout)
        if not ready:
            raise TimeoutError("stdio read timed out")
        return os.read(self.in_fd, 4096)


class RspClient:
    def __init__(self, transport):
        self.transport = transport
        self.buf = b""
        self.saw_ack = False

    def _fill(self):
        chunk = self.transport.recv()
        if not chunk:
            raise EOFError("connection closed")
        self.buf += chunk

    def send_packet(self, payload):
        self.transport.send(encode_packet(payload))

    def recv_packet(self):
        while True:
            if not self.buf:
                self._fill()
                continue
            if self.buf.startswith(b"+"):
                self.saw_ack = True
                self.buf = self.buf[1:]
                continue
            if self.buf.startswith(b"-"):
                raise AssertionError("server sent NAK")
            if self.buf.startswith(b"$"):
                end = self.buf.find(b"#")
                if end == -1 or len(self.buf) < end + 3:
                    self._fill()
                    continue
                frame = self.buf[: end + 3]
                self.buf = self.buf[end + 3 :]
                return decode_packet(frame)
            raise AssertionError(f"unexpected response bytes {self.buf[:16]!r}")

    def request(self, payload, expect_ack=True):
        self.saw_ack = False
        self.send_packet(payload)
        response = self.recv_packet()
        if expect_ack:
            assert self.saw_ack, f"missing ACK for {payload!r}"
        else:
            assert not self.saw_ack, f"unexpected ACK for {payload!r}"
        return response

    def send_kill_and_expect_ack(self):
        self.send_packet(b"k")
        while True:
            if not self.buf:
                self._fill()
                continue
            if self.buf.startswith(b"+"):
                self.buf = self.buf[1:]
                return
            raise AssertionError(f"unexpected kill reply {self.buf[:16]!r}")


def parse_regs(regs_hex):
    assert len(regs_hex) == 136, len(regs_hex)
    raw = bytes.fromhex(regs_hex)
    pc = int.from_bytes(raw[60:64], "little")
    cpsr = int.from_bytes(raw[64:68], "little")
    return pc, cpsr


def exercise_protocol(client):
    supported = client.request("qSupported:multiprocess+;swbreak+;qXfer:features:read+;QStartNoAckMode+").decode("ascii")
    assert "PacketSize=4000" in supported, supported
    for feature in (
        "multiprocess-",
        "qXfer:features:read+",
        "qXfer:memory-map:read-",
        "qXfer:threads:read-",
        "swbreak+",
        "QStartNoAckMode+",
        "vContSupported+",
        "QPassSignals+",
    ):
        assert feature in supported, (feature, supported)
    assert client.request("?").decode("ascii") == "S05"

    assert client.request("!") == b"OK"
    assert client.request("Hg0") == b"OK"
    assert client.request("Hc-1") == b"OK"
    assert client.request("Hc0") == b"OK"
    assert client.request("Hg2") == b"E01"
    assert client.request("qC") == b"QC1"
    assert client.request("qfThreadInfo") == b"m1"
    assert client.request("qsThreadInfo") == b"l"
    assert client.request("QPassSignals:0e") == b"OK"
    assert client.request("QProgramSignals:00") == b"OK"
    assert client.request("qSymbol::") == b"OK"
    assert client.request("qOffsets") == b""
    assert client.request("qTStatus") == b""
    assert client.request("qTfV") == b""
    assert client.request("qTsV") == b""
    assert client.request("vMustReplyEmpty") == b""

    xml_parts = []
    offset = 0
    while True:
        chunk = client.request(f"qXfer:features:read:target.xml:{offset:x},40")
        assert chunk[:1] in (b"m", b"l"), chunk
        xml_parts.append(chunk[1:])
        offset += len(chunk) - 1
        if chunk[:1] == b"l":
            break
    xml = b"".join(xml_parts)
    assert b"<architecture>arm</architecture>" in xml, xml
    assert b'<reg name="r0" bitsize="32" type="uint32"/>' in xml, xml
    assert b'<reg name="r15" bitsize="32" type="code_ptr"/>' in xml, xml
    assert b'<reg name="cpsr" bitsize="32" type="uint32"/>' in xml, xml
    assert xml.count(b"<reg ") == 17, xml
    assert client.request("qXfer:features:read:target.xml:zz,10") == b"E01"
    assert client.request("qXfer:features:read:target.xml:0,zz") == b"E01"
    assert client.request("qXfer:features:read:target.xml:0") == b"E01"
    assert client.request("qXfer:features:read:target.xml:fff,10") == b"l"
    assert client.request("qXfer:features:read:other.xml:0,10") == b""

    regs_hex = client.request("g").decode("ascii")
    pc, _ = parse_regs(regs_hex)
    assert client.request("p0").decode("ascii") == regs_hex[0:8]
    assert client.request("pf").decode("ascii") == regs_hex[120:128]
    assert client.request("p10").decode("ascii") == regs_hex[128:136]
    assert client.request("p11") == b"E01"
    assert client.request("P0=78563412") == b"OK"
    assert client.request("p0") == b"78563412"
    assert client.request(f"P0={regs_hex[0:8]}") == b"OK"
    assert client.request("p0").decode("ascii") == regs_hex[0:8]
    assert client.request("P0=1234") == b"E01"

    assert len(client.request(f"m{pc:08x},4")) == 4
    assert len(client.request("m02000000,8")) == 8
    assert client.request("M02000100,4:deadbeef") == b"OK"
    assert client.request("m02000100,4") == bytes.fromhex("deadbeef")

    assert client.request("s") == b"T05"
    pc_after, cpsr_after = parse_regs(client.request("g").decode("ascii"))
    assert pc_after != pc, (hex(pc), hex(pc_after))
    step = 2 if (cpsr_after & 0x20) else 4
    breakpoint_pc = (pc_after + step) & 0xFFFFFFFF
    bp = f"Z0,{breakpoint_pc:08x},4"
    assert client.request(bp) == b"OK"
    assert client.request("c") == b"T05"
    pc_hit, _ = parse_regs(client.request("g").decode("ascii"))
    assert pc_hit == breakpoint_pc, (hex(pc_hit), hex(breakpoint_pc))
    assert client.request(f"z0,{breakpoint_pc:08x},4") == b"OK"
    assert client.request("D") == b"OK"


def launch_socket_server(binary, rom):
    probe = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    probe.bind(("127.0.0.1", 0))
    port = probe.getsockname()[1]
    probe.close()
    proc = subprocess.Popen(
        [binary, "--rom", rom, "--port", str(port)],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
    )
    deadline = time.time() + 10.0
    while time.time() < deadline:
        if proc.poll() is not None:
            err = proc.stderr.read().decode("utf-8", "replace")
            raise AssertionError(f"server exited early ({proc.returncode}): {err}")
        try:
            conn = socket.create_connection(("127.0.0.1", port), timeout=0.5)
            conn.settimeout(10.0)
            return proc, conn, port
        except OSError:
            time.sleep(0.02)
    proc.kill()
    raise AssertionError("server did not start listening")


def connect_socket(port):
    deadline = time.time() + 5.0
    while time.time() < deadline:
        try:
            conn = socket.create_connection(("127.0.0.1", port), timeout=0.5)
            conn.settimeout(10.0)
            return conn
        except OSError:
            time.sleep(0.02)
    raise AssertionError("could not reconnect to server")


def smoke_socket(binary, rom):
    proc, conn, port = launch_socket_server(binary, rom)
    try:
        first = RspClient(SocketTransport(conn))
        assert b"PacketSize=4000" in first.request("qSupported")
        assert first.request("QStartNoAckMode") == b"OK"
        assert first.request("qAttached", expect_ack=False) == b"1"
        conn.close()

        conn2 = connect_socket(port)
        try:
            client = RspClient(SocketTransport(conn2))
            exercise_protocol(client)
            client.send_kill_and_expect_ack()
        finally:
            conn2.close()
        assert proc.wait(timeout=10) == 0
        err = proc.stderr.read().decode("utf-8", "replace")
        assert err == "", err
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
    print("socket smoke ok")


def smoke_stdio(binary, rom):
    proc = subprocess.Popen(
        [binary, "--rom", rom, "--stdio"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        bufsize=0,
    )
    try:
        client = RspClient(FdTransport(proc.stdin.fileno(), proc.stdout.fileno()))
        exercise_protocol(client)
        client.send_kill_and_expect_ack()
        assert proc.wait(timeout=10) == 0
        err = proc.stderr.read().decode("utf-8", "replace")
        assert err == "", err
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        for stream in (proc.stdin, proc.stdout, proc.stderr):
            if stream is not None:
                stream.close()
    print("stdio smoke ok")


def main():
    if len(sys.argv) != 3:
        print("usage: smoke.py <dust_desktop_gdb> <rom.nds>", file=sys.stderr)
        return 2
    binary, rom = sys.argv[1], sys.argv[2]
    smoke_socket(binary, rom)
    smoke_stdio(binary, rom)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
