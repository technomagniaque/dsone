#!/usr/bin/env python3
"""Just enough of TIDAL for dsone to play the test signal from it, and of
Spotify's web API for the pictures. The real ones are never reached: the
container has no network, only these names in its hosts.

fake_tidal.py FOLDER   writes FOLDER/ca.pem, for SSL_CERT_FILE."""

import base64
import json
import pathlib
import re
import ssl
import struct
import subprocess
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

import numpy as np
from websockets.sync.client import connect

import signal_check

RATE, SECONDS = 44100, 240
AUDIO_PORT = 8099
M48 = signal_check.M48


def u(x):
    return np.uint64(x)


def pcm(track):
    """signal_word() of signal.h, as 24-bit little-endian stereo."""
    i = np.arange(RATE * SECONDS, dtype=np.uint64)
    with np.errstate(over="ignore"):
        check = (i * u(2654435761) + u(track * 40503 + 0xABC)) >> u(7) & u(0xFFF)
        w = u(track) << u(40) | i << u(12) | check
        w ^= w >> u(25)
        w = w * u(0x9E3779B97F4B) & M48
        w ^= w >> u(23)
        w = w * u(0xBF58476D1CE5) & M48
        w ^= w >> u(25)
    both = np.stack([w >> u(24), w & u(0xFFFFFF)], axis=1).astype("<u4")
    return both.view(np.uint8).reshape(-1, 4)[:, :3].tobytes()


def wav(track, cache={}):
    if track not in cache:
        data = pcm(track)
        cache[track] = struct.pack("<4sI8sIHHIIHH4sI", b"RIFF", 36 + len(data), b"WAVEfmt ", 16,
                                   1, 2, RATE, RATE * 6, 6, 24, b"data", len(data)) + data
    return cache[track]


class Audio(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        body = wav(int(re.search(r"(\d+)\.wav", self.path)[1]))
        start = int((re.match(r"bytes=(\d+)-", self.headers.get("Range", "")) or [0, 0])[1])
        self.send_response(206 if "Range" in self.headers else 200)
        self.send_header("Content-Type", "audio/x-wav")
        self.send_header("Accept-Ranges", "bytes")
        self.send_header("Content-Length", str(len(body) - start))
        self.send_header("Content-Range", f"bytes {start}-{len(body) - 1}/{len(body)}")
        self.end_headers()
        try:
            self.wfile.write(body[start:])
        except OSError:
            pass

    def log_message(self, *_):
        pass


def thing(kind, n, name, **more):
    """An entry of Spotify's catalogue; everything in it is made up."""
    uri = f"spotify:{kind}:" + kind[0] * 19 + f"{n:03d}"
    return {"uri": uri, "id": uri.split(":")[2], "name": name, "images": [], **more}


def soloist(folder, command=None):
    """The name the fake Soloist was given; also hands it a command, as Spotify's
    servers do for a request made through the web API."""
    data = folder.parent / "config/dsone/services/spotify/soloist"
    args = pathlib.Path(f"/proc/{(data / 'soloist.pid').read_text()}/cmdline").read_text()
    if command:
        with connect(f"ws://127.0.0.1:{(data / 'ws.port').read_text()}") as socket:
            socket.send(json.dumps({"type": "command", **command}))
            while json.loads(socket.recv(timeout=5)).get("type") != "command_result":
                pass
    words = args.split("\0")
    return words[words.index("--device-name") + 1]


def spotify(path, asked, folder):
    if path.startswith("/v1/me/player/devices"):
        return {"devices": [{"id": "phone", "name": "Phone", "is_active": True},
                            {"id": "here", "name": soloist(folder), "is_active": False}]}
    if path == "/v1/me/player/play?device_id=here":
        with open(folder.parent / "started.json", "w") as f:
            json.dump(asked, f)
        soloist(folder, {"command": "play", "uri": asked["offset"]["uri"]})
        return {}
    by = {"artists": [thing("artist", 1, "Made-up Artist")]}
    lists = {
        "playlists": [thing("playlist", n, f"Test playlist {n}", items={"total": 10 * n},
                            owner={"display_name": "tester"}) for n in range(1, 7)],
        "albums": [{"album": thing("album", n, f"Test album {n}", total_tracks=9 + n,
                                   release_date=f"20{10 + n}-01-01", **by)} for n in range(1, 7)],
        "tracks": [{"track": thing("track", n, f"Test signal {n}", duration_ms=200000 + 7000 * n,
                                   album=thing("album", n, f"Test album {n}"), **by)}
                   for n in range(1, 13)],
    }
    if path.startswith("/api/token"):
        return {"access_token": "test", "token_type": "Bearer", "expires_in": 3600,
                "refresh_token": "test"}
    if m := re.match(r"/v1/(playlist|album)s/\w+?(\d+)$", path):
        kind, n = m[1], int(m[2])
        tracks = [t["track"] for t in lists["tracks"]]
        wrapped = [{"item": t} for t in tracks] if kind == "playlist" else tracks
        return thing(kind, n, f"Test {kind} {n}", **{
            "items" if kind == "playlist" else "tracks":
                {"items": wrapped, "total": len(tracks), "offset": 0, "next": None}})
    if path.startswith("/v1/me/library/contains"):
        return [False] * len(path.split("uris=")[1].split("%2C"))
    items = next((v for k, v in lists.items() if path.startswith(f"/v1/me/{k}")), [])
    return {"items": items, "total": len(items), "offset": 0, "next": None,
            "id": "tester", "display_name": "tester"}


class Api(BaseHTTPRequestHandler):
    def reply(self):
        sent = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if "spotify.com" in self.headers.get("Host", ""):
            asked = json.loads(sent) if sent.startswith(b"{") else None
            body = spotify(self.path, asked, self.server.folder)
        elif m := re.search(r"/tracks/(\d+)/playbackinfo", self.path):
            manifest = {"urls": [f"http://127.0.0.1:{AUDIO_PORT}/{m[1]}.wav"], "codecs": "flac",
                        "mimeType": "audio/flac", "encryptionType": "NONE"}
            body = {"trackId": int(m[1]), "manifestMimeType": "application/vnd.tidal.bts",
                    "manifest": base64.b64encode(json.dumps(manifest).encode()).decode(),
                    "audioQuality": "HI_RES_LOSSLESS", "bitDepth": 24, "sampleRate": RATE}
        elif self.path.startswith("/v1/sessions"):
            body = {"userId": 1, "countryCode": "CA", "sessionId": "test"}
        else:
            body = {"items": [], "rows": [], "totalNumberOfItems": 0, "limit": 50, "offset": 0}
        data = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    do_GET = do_POST = do_PUT = reply

    def log_message(self, form, *args):
        print(form % args, flush=True)


def certificate(folder):
    """A throwaway authority that only this container trusts."""
    names = ",".join("DNS:" + n for n in (
        "api.tidal.com", "auth.tidal.com", "openapi.tidal.com",
        "accounts.spotify.com", "api.spotify.com"))
    subprocess.check_call(
        ["openssl", "req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:P-256",
         "-nodes", "-days", "2", "-subj", "/CN=test", "-addext", f"subjectAltName={names}",
         "-keyout", folder / "key.pem", "-out", folder / "ca.pem"], stderr=subprocess.DEVNULL)


def main():
    folder = pathlib.Path(sys.argv[1])
    certificate(folder)
    context = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    context.load_cert_chain(folder / "ca.pem", folder / "key.pem")
    audio = ThreadingHTTPServer(("127.0.0.1", AUDIO_PORT), Audio)
    threading.Thread(target=audio.serve_forever, daemon=True).start()
    for t in (200, 201):
        wav(t)
    api = ThreadingHTTPServer(("127.0.0.1", 443), Api)
    api.folder = folder
    api.socket = context.wrap_socket(api.socket, server_side=True)
    (folder / "ready").touch()
    api.serve_forever()


if __name__ == "__main__":
    main()
