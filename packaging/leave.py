#!/usr/bin/env python3
"""Ends the app as a log out does, in the middle of a download, and starts it again.

    leave.py <path to bloodlust>

Both programs have to leave by themselves, and the next start has to go on where the first one was.
It needs a display and nothing but Python.
"""

import json
import os
import signal
import subprocess
import sys
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

WINDOWS = os.name == "nt"
BLOCK = 64 * 1024
SIZE = 512 * BLOCK
# No byte of it is 0, so what is not written yet can be told from what is.
FILE = bytes(at * 7 % 251 + 1 for at in range(SIZE))
# So slow that the core, which saves every few seconds, has always something left to save.
FIRST_PACE = 2 * 1024 * 1024


class Server(ThreadingHTTPServer):
    daemon_threads = True
    pace = FIRST_PACE
    sent = 0
    turn = threading.Lock()

    def __init__(self, *args):
        super().__init__(*args)
        self.asked = []


class Answer(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        first, last = 0, SIZE - 1
        wanted = self.headers.get("Range")
        if wanted:
            start, _, end = wanted.removeprefix("bytes=").partition("-")
            first, last = int(start), min(int(end or last), last)
        self.server.asked.append((first, last + 1))
        self.send_response(206 if wanted else 200)
        self.send_header("Content-Length", str(last + 1 - first))
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("ETag", '"night"')
        if wanted:
            self.send_header("Content-Range", f"bytes {first}-{last}/{SIZE}")
        self.end_headers()
        for at in range(first, last + 1, BLOCK):
            part = FILE[at : min(at + BLOCK, last + 1)]
            # One lock for all connections, so that the pace is that of all together.
            with self.server.turn:
                time.sleep(len(part) / self.server.pace)
                self.wfile.write(part)
                self.server.sent += len(part)

    def handle(self):
        try:
            super().handle()
        except ConnectionError:
            pass

    def log_message(self, *_):
        pass


def wait_until(what, look, seconds=60):
    until = time.monotonic() + seconds
    while time.monotonic() < until:
        found = look()
        if found:
            return found
        time.sleep(0.1)
    sys.exit(f"waited {seconds} s for this: {what}")


def core_of(app):
    """The number of its core. Windows says nothing about parents, but there is only one here."""
    ask = ["pgrep", "-P", str(app.pid), "-x", "bloodlust-core"]
    if WINDOWS:
        ask = ["tasklist", "/NH", "/FO", "CSV", "/FI", "IMAGENAME eq bloodlust-core.exe"]
    said = subprocess.run(ask, capture_output=True, text=True).stdout.strip()
    number = said.split('","')[1] if '","' in said else said
    return number or sys.exit("the app has no core")


def lives(number):
    ask = ["ps", "-p", number]
    if WINDOWS:
        ask = ["tasklist", "/NH", "/FO", "CSV", "/FI", f"PID eq {number}"]
    return "bloodlust" in subprocess.run(ask, capture_output=True, text=True).stdout


def end_session(app):
    if not WINDOWS:
        app.send_signal(signal.SIGTERM)
        return
    import ctypes
    from ctypes import wintypes

    user = ctypes.WinDLL("user32", use_last_error=True)
    user.FindWindowW.restype = wintypes.HWND
    send = user.SendMessageTimeoutW
    send.argtypes = [
        wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM,
        wintypes.UINT, wintypes.UINT, ctypes.POINTER(ctypes.c_size_t),
    ]
    window = user.FindWindowW("RuneSession", None)
    if not window:
        sys.exit("nothing listens for the end of the session")
    # WM_QUERYENDSESSION and WM_ENDSESSION, for a log off, with the 5 s that Windows gives.
    logoff = ctypes.c_long(-0x80000000).value
    for message, sure in [(0x11, 0), (0x16, 1)]:
        answer = ctypes.c_size_t(0)
        if not send(window, message, sure, logoff, 0, 5000, ctypes.byref(answer)):
            sys.exit(f"no answer to the message {message:#x} within 5 s")
        if message == 0x11 and not answer.value:
            sys.exit("the app does not let the session end")


def saved(data):
    """What the list has for the only download: its unfinished file, and the parts that it has."""
    lines = Path(data, "ledger.log").read_text(encoding="utf-8").splitlines()
    puts = [line["p"] for line in map(json.loads, lines) if "p" in line]
    parts = [(part["from"], part["until"]) for part in puts[-1].get("spans", [])]
    return Path(puts[-1]["part"]), parts


def main():
    program = Path(sys.argv[1]).resolve()
    server = Server(("127.0.0.1", 0), Answer)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as home:
        folders = {"BLOODLUST_DATA_DIR": f"{home}/data", "BLOODLUST_DOWNLOAD_DIR": f"{home}/files"}
        own = os.environ | folders

        def start(*args):
            return subprocess.Popen([program, *args], env=own)

        def listed():
            asked = subprocess.run(
                [program, "--list", "--json"], env=own, capture_output=True, text=True
            )
            return json.loads(asked.stdout) if asked.returncode == 0 else []

        def leaves(app):
            core = core_of(app)
            end_session(app)
            wait_until("the app leaves by itself", lambda: app.poll() is not None, 15)
            wait_until("the core leaves by itself", lambda: not lives(core), 1)

        app = start(f"http://127.0.0.1:{server.server_port}/night.bin", "--quiet")
        wait_until("a third of the file", lambda: server.sent > SIZE // 3)
        leaves(app)

        # Not what the server has sent: some of that never came out of the system's own buffers.
        file, parts = saved(folders["BLOODLUST_DATA_DIR"])
        there = sum(until - first for first, until in parts)
        known = bytearray(SIZE)
        for first, until in parts:
            known[first:until] = FILE[first:until]
        written = file.read_bytes().ljust(SIZE, b"\0")
        lost = SIZE - written.count(0) - there
        print(f"{there} bytes are saved, in {len(parts)} parts, and {lost} more are written")
        if written != known:
            sys.exit("what is saved is not what is in the file")

        server.pace = 100 * FIRST_PACE
        server.asked.clear()
        app = start()
        done = wait_until(
            "the rest of the file", lambda: [own for own in listed() if own["status"] == "finished"]
        )
        print(f"the second start asked for {sorted(server.asked)}")
        # The first two bytes are how it asks whether the file is still the same.
        rest = [part for part in server.asked if part != (0, 2)]
        if any(first < until and start < end for first, end in rest for start, until in parts):
            sys.exit("the second start asked for something that was there")
        if Path(done[0]["folder"], done[0]["name"]).read_bytes() != FILE:
            sys.exit("the file came out wrong")
        leaves(app)


main()
