"""Opt-in native ABI test for a dedicated, echo-only peer without OTP.

    python -I tests/native-bridge.py LIBRARY CLIENT_JSON HOST_ID [--cancel]

Supply the temporary password on stdin. --cancel sends a manual approval
request to a test Host. Leave the request unanswered during this test.
"""
import argparse
import ctypes as c
import json
import os
from pathlib import Path
import socket
import sys
from threading import Timer


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("library", type=Path)
    parser.add_argument("client", type=Path)
    parser.add_argument("peer")
    parser.add_argument("--cancel", action="store_true")
    args = parser.parse_args()
    config = json.loads(args.client.read_text(encoding="utf-8"))
    assert not config["verifier"], "use a controller profile"
    lib = c.CDLL(str(args.library.resolve()))
    for name, result, params in [
        ("neko_ensure_identity", c.c_void_p, [c.c_char_p]),
        ("neko_connect_bridge", c.c_void_p, [c.c_char_p]),
        ("neko_cancel_connect", None, [c.c_uint64]),
        ("neko_bridge_alive", c.c_int32, [c.c_uint64]),
        ("neko_bridge_requests", c.c_void_p, [c.c_uint64, c.c_char_p]),
        ("neko_bridge_close", None, [c.c_uint64]),
        ("neko_string_free", None, [c.c_void_p]),
    ]:
        fn = getattr(lib, name)
        fn.argtypes = params
        fn.restype = result

    def decode(ptr):
        assert ptr
        try:
            return json.loads(c.string_at(ptr))
        finally:
            lib.neko_string_free(ptr)

    path = str(args.client.resolve())
    identity = decode(lib.neko_ensure_identity(path.encode()))
    assert identity["ok"] and identity["id"] == config["id"]
    password = "" if args.cancel else sys.stdin.readline().rstrip("\r\n")
    if not args.cancel and not password:
        parser.error("expected temporary password on stdin")
    options = {key: config[key] for key in ("server", "relay", "key")}
    options.update(identity_path=path, peer=args.peer, password=password,
                   service="echo", route="relay", connect_id=51)
    cancel = Timer(4.0, lib.neko_cancel_connect, (51,))
    if args.cancel:
        cancel.start()
    try:
        result = decode(lib.neko_connect_bridge(json.dumps(options).encode()))
    finally:
        cancel.cancel()
    if args.cancel:
        if result["ok"]:
            lib.neko_bridge_close(result["handle"])
            raise AssertionError("unexpected approval on test device")
        assert "connection cancelled" in result["error"]
        print("PASS cancelled manual connection")
        return
    assert result["ok"], "connection failed"
    handle = result["handle"]
    try:
        assert lib.neko_bridge_alive(handle) == 1
        assert not decode(lib.neko_bridge_requests(handle, b'{"cmd":"list"}'))["ok"]
        with socket.create_connection(("127.0.0.1", result["port"]), 10) as sock:
            data = os.urandom(65536)
            sock.sendall(bytes.fromhex(result["token"]) + data)
            received = bytearray()
            while len(received) < len(data):
                chunk = sock.recv(len(data) - len(received))
                if not chunk:
                    raise EOFError("echo stream closed early")
                received.extend(chunk)
            assert data == received
    finally:
        lib.neko_bridge_close(handle)
    assert lib.neko_bridge_alive(handle) == 0
    print("PASS native ABI, unauthorised delegation refused, 64 KiB echo, handle cleanup")


if __name__ == "__main__":
    main()
