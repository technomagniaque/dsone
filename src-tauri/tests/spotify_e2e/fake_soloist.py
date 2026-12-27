#!/usr/bin/env python3
"""A stand-in for Spotify Soloist: same command line, same local WebSocket, but
it plays a computed test signal. It never talks to Spotify and holds none of its
code. Follows https://developer.spotify.com/documentation/soloist

Environment: FAKE_TRACK_SECONDS (default 1200), FAKE_SKIP_MS (time before a new
position is heard, the old audio going on meanwhile; default 0), FAKE_LOG,
FAKE_SIGNED_OUT (wait for SIGUSR1, as if someone chose the device in the app).
"""

import argparse
import asyncio
import json
import os
import pathlib
import signal
import sys
import time

import websockets

RATE = 44100
HERE = pathlib.Path(__file__).resolve().parent
LENGTH = int(float(os.environ.get("FAKE_TRACK_SECONDS", "1200")) * RATE)
SKIP = float(os.environ.get("FAKE_SKIP_MS", "0")) / 1000


def track_entity(n):
    def named(kind, letter, name):
        uri = f"spotify:{kind}:{letter * 19}{n:03d}"
        return {"uri": uri, "entity_type": kind, "decorations": {"identity": {"name": name}}}

    entity = named("track", "t", f"Test signal {n}")
    entity["decorations"] |= {
        "parent": {"entity": named("album", "a", "Bit by bit")},
        "creators": [{"entity": named("artist", "r", "dsone tests")}],
        "playback": {"duration_ms": LENGTH * 1000 // RATE, "content_ratings": []},
    }
    return entity


class Player:
    def __init__(self, sound):
        self.sound, self.clients = sound, set()
        self.track, self.status, self.volume = 1, "idle", 100
        self.shuffle, self.repeat = False, "off"
        self.signed_in = not os.environ.get("FAKE_SIGNED_OUT")
        self.anchor, self.since = 0.0, time.time()
        self.quality = {"tier": "lossless", "source_bit_depth": 24}
        self.item = None

    def position(self):
        moving = time.time() - self.since if self.status == "playing" else 0
        return self.anchor + moving

    def move(self, position, status=None):
        self.anchor, self.since = position, time.time()
        self.status = status or self.status

    def tell(self, line):
        self.sound.stdin.write(f"{line}\n".encode())

    def state(self):
        return {
            "type": "playback_state",
            "status": self.status,
            "audio_quality": self.quality,
            "item": self.item or track_entity(self.track),
            "context": track_entity(self.track)["decorations"]["parent"]["entity"],
            "position": self.anchor_message(),
            "volume": self.volume,
            "is_active": True,
            "options": {"shuffle": self.shuffle, "repeat": self.repeat, "playback_speed": 1.0},
        }

    def anchor_message(self):
        return {
            "position_ms": int(self.position() * 1000),
            "timestamp_ms": int(time.time() * 1000),
            "speed": 1.0 if self.status == "playing" else 0.0,
        }

    async def send(self, message):
        log({"sent": message.get("type"), "status": message.get("status")})
        for c in list(self.clients):
            try:
                await c.send(json.dumps(message))
            except websockets.ConnectionClosed:
                pass

    async def jump(self, track, position, status="playing"):
        """What a skip or a seek does: the old audio may go on for a moment."""
        if SKIP:
            await asyncio.sleep(SKIP)
        changed = track != self.track
        self.track = track
        self.move(position, status)
        self.tell(f"play {track} {int(position * RATE)}")
        if self.status != "playing":
            self.tell("pause")
        log({"heard": track, "frame": int(position * RATE)})
        if changed:
            await self.send({"type": "track_changed", "item": track_entity(track)})
        await self.send(self.state())
        await self.send({"type": "position_sync", "position": self.anchor_message()})

    async def command(self, m):
        name = m.get("command")
        if not self.signed_in and name != "set_volume":
            await self.send({"type": "error", "message": "command requires authentication"})
        elif name == "play" and m.get("uri"):
            tail = m["uri"][-3:]
            await self.jump(int(tail) if tail.isdigit() else 1, 0.0)
        elif name == "play":
            if self.status == "idle":
                await self.jump(self.track, 0.0)
            else:
                self.move(self.position(), "playing")
                self.tell("resume")
                await self.send({"type": "playback_changed", "status": "playing"})
                await self.send(self.state())
        elif name == "pause":
            self.move(self.position(), "paused")
            self.tell("pause")
            await self.send({"type": "playback_changed", "status": "paused"})
            await self.send(self.state())
        elif name == "skip_next":
            await self.jump(self.track + 1, 0.0)
        elif name == "skip_prev":
            await self.jump(max(1, self.track - 1), 0.0)
        elif name == "seek":
            await self.jump(self.track, m["position_ms"] / 1000, self.status)
        elif name == "set_volume":
            self.volume = m["volume"]
            await self.send({"type": "volume_changed", "volume": self.volume})
        elif name == "set_shuffle":
            self.shuffle = m["enabled"]
        elif name == "set_repeat_context":
            self.repeat = "context" if m["enabled"] else "off"
        elif name == "set_repeat_track":
            self.repeat = "track" if m["enabled"] else "off"
        elif name == "test_show":  # Not a real command: what the bench wants reported.
            self.quality = m.get("quality", self.quality)
            self.item = m.get("item")
            await self.send({"type": "track_changed", "item": self.item or track_entity(self.track)})
            await self.send(self.state())
        elif name == "get_state":
            await self.send(self.state())
        else:
            await self.send({"type": "error", "message": f"unknown command {name}"})

    async def client(self, socket):
        self.clients.add(socket)
        await socket.send(json.dumps(self.auth()))
        if self.signed_in:
            await socket.send(json.dumps(self.state()))
        try:
            async for text in socket:
                message = json.loads(text)
                log({"command": message})
                await socket.send(json.dumps({"type": "command_result", "command": message.get("command")}))
                await self.command(message)
        except websockets.ConnectionClosed:
            pass
        finally:
            self.clients.discard(socket)

    def auth(self):
        return {"type": "auth_state", "logged_in": self.signed_in, "is_active": self.signed_in,
                "device_name": "fake"}

    async def sign_in(self):
        self.signed_in = True
        await self.send(self.auth())
        await self.send(self.state())

    async def follow(self):
        """The sound moved on to the next track by itself."""
        while line := await self.sound.stdout.readline():
            kind, number = line.split()
            if kind == b"P":
                log({"played": int(number), "track": self.track})
                continue
            self.track = int(number)
            self.move(0.0)
            await self.send({"type": "track_changed", "item": track_entity(self.track)})
            await self.send(self.state())


def journal(text):
    """The real one writes its journal to standard output."""
    stamp = time.strftime("%Y-%m-%d %H:%M:%S")
    print(f"{stamp}.{int(time.time() * 1000) % 1000:03d}: {text}", flush=True)


def log(entry):
    if path := os.environ.get("FAKE_LOG"):
        with open(path, "a") as f:
            f.write(json.dumps({"t": time.monotonic(), **entry}) + "\n")


async def run(args):
    data = pathlib.Path(args.data_dir)
    if not (data / "key").exists():
        sys.exit("no API key: run setup-api-key first")
    journal("client expires in 89 days")
    host, port = args.ws.rsplit(":", 1)
    sound = await asyncio.create_subprocess_exec(
        HERE / "fake_sound", args.audio_device, str(LENGTH),
        stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
    )
    player = Player(sound)
    stop = asyncio.Event()
    for s in (signal.SIGTERM, signal.SIGINT):
        asyncio.get_running_loop().add_signal_handler(s, stop.set)
    asyncio.get_running_loop().add_signal_handler(
        signal.SIGUSR1, lambda: asyncio.ensure_future(player.sign_in()))
    files = [data / "soloist.pid", data / "ws.addr", data / "ws.port"]
    async with websockets.serve(player.client, host, int(port)) as server:
        for f, text in zip(files, (os.getpid(), host, server.sockets[0].getsockname()[1])):
            f.write_text(str(text))
        follow = asyncio.create_task(player.follow())
        await stop.wait()
        follow.cancel()
    sound.terminate()
    for f in files:
        f.unlink(missing_ok=True)


def main():
    if "--version" in sys.argv:
        print("soloist 0.0.0-fake")
        return
    p = argparse.ArgumentParser()
    if sys.argv[1:2] == ["setup-api-key"]:
        p.add_argument("setup")
        p.add_argument("--data-dir", required=True)
        folder = pathlib.Path(p.parse_args().data_dir)
        if not sys.stdin.readline().strip():
            sys.exit(1)
        (folder / "key").touch()  # The key itself is never kept.
        return
    for option in ("device-name", "data-dir", "cache-dir", "cache-size", "ws", "audio-device",
                   "initial-volume", "volume-normalization"):
        p.add_argument(f"--{option}", required=True)
    p.add_argument("--volume-passthrough", action="store_true", required=True)
    asyncio.run(run(p.parse_args()))


main()
