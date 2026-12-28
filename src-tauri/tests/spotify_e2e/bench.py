"""The real dsone, in a throwaway desktop: PipeWire, a virtual screen, a fake
Soloist and a sound card that records what it plays. Runs inside the container
of `Dockerfile`; see README.md."""

import base64
import json
import os
import pathlib
import shutil
import signal
import subprocess
import threading
import time
import urllib.error
import urllib.request

import numpy as np
from websockets.sync.client import connect

import signal_check

HERE = pathlib.Path(__file__).resolve().parent
RATE = 44100
now = time.monotonic


def wait_for(what, test, limit=30.0, step=0.05):
    end = now() + limit
    while now() < end:
        if (r := test()) not in (None, False):
            return r
        time.sleep(step)
    raise AssertionError(f"timed out waiting for {what}")


class Bench:
    def __init__(self, binary, folder, env=None, card="", scale=1, rate=48000):
        """`card`: extra options of the test card, e.g. "ppm 200 pause 0".
        `rate`: of the desktop. At 44100 its output can be decoded too."""
        self.dir = pathlib.Path(folder)
        self.binary = binary
        self.processes = []
        self.scale = scale
        self.rate = rate
        for d in ("run", "home", "config", "data", "cache", "tools"):
            (self.dir / d).mkdir(parents=True, mode=0o700)
        self.record = self.dir / "card.raw"
        self.env = {
            **os.environ,
            "HOME": str(self.dir / "home"),
            "XDG_RUNTIME_DIR": str(self.dir / "run"),
            "XDG_CONFIG_HOME": str(self.dir / "config"),
            "XDG_DATA_HOME": str(self.dir / "data"),
            "XDG_CACHE_HOME": str(self.dir / "cache"),
            "ALSA_PLUGIN_DIR": str(self.dir / "tools"),
            "FAKE_LOG": str(self.dir / "soloist.log"),
            "DISPLAY": ":77",
            "GDK_BACKEND": "x11",
            "GDK_SCALE": str(scale),
            "LIBGL_ALWAYS_SOFTWARE": "1",
            "WEBKIT_DISABLE_DMABUF_RENDERER": "1",
            "RUST_LOG": "tauri_app_lib=debug,info",
            "TAURI_AUTOMATION": "true",
            "TAURI_WEBVIEW_AUTOMATION": "true",
            **(env or {}),
        }
        self.build_tools(card)

    def build_tools(self, card):
        t = self.dir / "tools"
        flags = subprocess.check_output(
            ["pkg-config", "--cflags", "--libs", "libpipewire-0.3"], text=True).split()
        subprocess.check_call(["gcc", "-O2", "-o", t / "fake_sound", HERE / "fake_sound.c", *flags,
                               "-lpthread"])
        subprocess.check_call(["gcc", "-O2", "-shared", "-fPIC", "-DPIC", "-o",
                               t / "libasound_module_pcm_testcard.so", HERE / "test_card.c",
                               "-lasound", "-lpthread"])
        self.set_card(card)
        # Beside the others in the config folder, where dsone installs Soloist.
        self.soloist_dir = self.dir / "config/dsone/services/spotify"

    def set_card(self, options):
        lib = self.dir / "tools/libasound_module_pcm_testcard.so"
        (self.dir / "home/.asoundrc").write_text(
            f'pcm_type.testcard {{ lib "{lib}" }}\n'
            f'pcm.testcard {{ type testcard record "{self.record}" {options} }}\n')

    def install_soloist(self):
        b = self.soloist_dir / "bin"
        b.mkdir(parents=True, exist_ok=True)
        shutil.copy(HERE / "fake_soloist.py", b / "soloist")
        shutil.copy(self.dir / "tools/fake_sound", b / "fake_sound")
        os.chmod(b / "soloist", 0o700)

    def spawn(self, name, *args, output=None):
        log = open(self.dir / f"{name}.txt", "ab")
        out = open(output, "ab") if output else log
        p = subprocess.Popen(args, env=self.env, stdout=out, stderr=log, start_new_session=True)
        self.processes.append(p)
        return p

    def start_pipewire(self):
        conf = self.dir / "config/pipewire/pipewire.conf.d"
        conf.mkdir(parents=True, exist_ok=True)
        (conf / "rate.conf").write_text(
            f"context.properties = {{ default.clock.rate = {self.rate} "
            f"default.clock.allowed-rates = [ {self.rate} ] }}\n")
        self.pipewire = self.spawn("pipewire", "pipewire")
        wait_for("PipeWire", (self.dir / "run/pipewire-0").exists)
        self.wireplumber = self.spawn("wireplumber", "wireplumber")
        self.pulse = self.spawn("pipewire-pulse", "pipewire-pulse")
        # The desktop's sound card.
        subprocess.check_call(
            ["pw-cli", "create-node", "adapter",
             "{ factory.name=support.null-audio-sink node.name=desktop media.class=Audio/Sink "
             "object.linger=true audio.position=[FL FR] "
             f"audio.rate={self.rate} "
             "monitor.channel-volumes=false priority.session=1000 }"],
            env=self.env, stdout=subprocess.DEVNULL)

    def start(self):
        address = subprocess.check_output(
            ["dbus-daemon", "--session", "--fork", "--print-address"], text=True, env=self.env)
        self.env["DBUS_SESSION_BUS_ADDRESS"] = address.strip()
        size = f"{1280 * self.scale}x{800 * self.scale}x24"
        self.spawn("xvfb", "Xvfb", ":77", "-screen", "0", size, "-nolisten", "tcp")
        wait_for("Xvfb", pathlib.Path("/tmp/.X11-unix/X77").exists)
        self.start_pipewire()
        self.spawn("webdriver", "WebKitWebDriver", "--port=4477")
        wait_for("WebDriver", lambda: self.driver("GET", "/status", quiet=True))
        self.launch()

    def launch(self):
        options = {"binary": str(self.binary), "args": []}
        r = self.driver("POST", "/session", {
            "capabilities": {"alwaysMatch": {"webkitgtk:browserOptions": options}}})
        self.session = f"/session/{r['sessionId']}"
        self.driver("POST", self.session + "/timeouts", {"script": 60000})
        wait_for("the window", lambda: self.js("return !!window.__TAURI_INTERNALS__"))

    def quit_app(self):
        self.driver("DELETE", self.session, quiet=True)

    def driver(self, method, path, body=None, quiet=False):
        data = json.dumps(body or {}).encode() if method == "POST" else None
        q = urllib.request.Request("http://127.0.0.1:4477" + path, data, method=method,
                                   headers={"Content-Type": "application/json"})
        try:
            with urllib.request.urlopen(q, timeout=90) as r:
                return json.loads(r.read())["value"] or True
        except urllib.error.HTTPError as e:
            raise RuntimeError(e.read().decode()[:600]) from None
        except OSError:
            if quiet:
                return None
            raise

    def js(self, script, *args):
        r = self.driver("POST", self.session + "/execute/sync", {"script": script, "args": args})
        return None if r is True and "return true" in script else r

    def call(self, command, **args):
        """A Tauri command, exactly as the interface sends it."""
        r = self.driver("POST", self.session + "/execute/async", {
            "script": "const [c, a, done] = arguments; const at = Date.now();"
                      "window.__TAURI_INTERNALS__.invoke(c, a)"
                      ".then(v => done({at, ok: v ?? null}), e => done({at, error: JSON.stringify(e)}))",
            "args": [command, args]})
        # When the interface sent it: WebDriver itself can take seconds.
        self.sent = r["at"] / 1000 - time.time() + now()
        if "error" in r:
            raise RuntimeError(f"{command}: {r['error']}")
        return r["ok"]

    def screenshot(self, path):
        pathlib.Path(path).write_bytes(
            base64.b64decode(self.driver("GET", self.session + "/screenshot")))

    def resize(self, width, height):
        self.driver("POST", self.session + "/window/rect", {"width": width, "height": height})
        time.sleep(1)

    def phone(self, command, **fields):
        """What someone does in the Spotify app, behind dsone's back."""
        port = (self.soloist_dir / "soloist/ws.port").read_text()
        with connect(f"ws://127.0.0.1:{port}") as s:
            s.send(json.dumps({"type": "command", "command": command, **fields}))
            while json.loads(s.recv(5))["type"] != "command_result":
                pass
            return now()

    def spotify(self):
        return self.call("spotify_get_state")

    def exclusive(self, buffer_ms, **more):
        config = self.call("get_audio_output_config") | {"alsaBufferMs": buffer_ms} | more
        self.call("set_audio_output_config", config=config)
        self.call("set_exclusive_device", device="testcard")
        self.call("set_exclusive_mode", enabled=True)
        self.call("set_bit_perfect", enabled=True)

    def ahead(self, card):
        """(seconds of audio Soloist has played, seconds of it not heard yet).
        One track at a time."""
        last = [e for e in self.soloist_log() if "played" in e][-1]
        heard = [p for p in card.pieces(max(0, card.total() - RATE)) if p[2] == last["track"]]
        if not heard:
            return None
        return last["played"] / RATE, (last["played"] - heard[-1][3] - heard[-1][1]) / RATE

    def soloist_log(self):
        p = self.dir / "soloist.log"
        return [json.loads(x) for x in p.read_text().splitlines()] if p.exists() else []

    def stop(self):
        try:
            self.quit_app()
        except Exception:  # noqa: BLE001 - leaving anyway
            pass
        for p in reversed(self.processes):
            if p.poll() is None:
                os.killpg(p.pid, signal.SIGTERM)
        for p in self.processes:
            try:
                p.wait(5)
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, signal.SIGKILL)


class Card:
    """What the test card played, and when."""

    def __init__(self, bench):
        self.path, self.log_path = bench.record, pathlib.Path(f"{bench.record}.log")

    def total(self):
        return self.path.stat().st_size // 8 if self.path.exists() else 0

    def events(self):
        if not self.log_path.exists():
            return []
        lines = [x.split() for x in self.log_path.read_text().splitlines() if x[0] != "#"]
        return [(float(t), e, int(n)) for t, e, n in lines]

    def frames(self, start=0, end=None):
        end = self.total() if end is None else end
        if end <= start:
            return np.empty((0, 2), np.int32)
        return np.fromfile(self.path, np.int32, (end - start) * 2, offset=start * 8).reshape(-1, 2)

    def pieces(self, start=0, end=None):
        """(first frame, count, track, first index), on absolute positions."""
        t, i = signal_check.decode(self.frames(start, end))
        return [(a + start, n, k, x) for a, n, k, x in signal_check.runs(t, i)]

    def time_of(self, frame):
        """When the card played `frame`."""
        found = None
        for t, e, n in self.events():
            if n > frame:
                break
            if e in ("start", "resume"):
                found = t + (frame - n) / RATE
        return found

    def last_sound_before_pause(self, since):
        return next((t for t, e, _ in self.events() if t > since and e in ("pause", "stop")), None)


class Desktop(Card):
    """What the desktop's sound card got: every program mixed. Times are good to
    one cycle of PipeWire (about 20 ms)."""

    def __init__(self, bench):
        self.path = bench.dir / f"desktop-{time.monotonic_ns()}.raw"
        self.path.touch()
        self.seen = [(now(), 0)]
        # Through its standard output: with --raw, PipeWire 1.4 writes there even
        # when it is given a file.
        self.process = bench.spawn(
            "pw-record", "pw-record", "--raw", "--target", "desktop", "-P",
            "{ stream.capture.sink=true }", "--format", "s32", "--rate", str(bench.rate),
            "--channels", "2", "-", output=self.path)
        threading.Thread(target=self.watch, daemon=True).start()

    def watch(self):
        while self.process.poll() is None:
            if (n := self.total()) != self.seen[-1][1]:
                self.seen.append((now(), n))
            time.sleep(0.003)

    def events(self):
        return []

    def time_of(self, frame):
        return next((t for t, n in self.seen if n > frame), None)
