#!/usr/bin/env python3
"""Pictures of the Spotify screens at each step, at scale 2, with made-up data.

screens.py BINARY FOLDER"""

import json
import os
import sys
import time
import urllib.parse
import urllib.request

from bench import HERE, Bench, wait_for

CLICK = """
const [what] = arguments;
const all = [...document.querySelectorAll('button,[role=tab],[role=menuitem],a')];
const b = all.find(b => (b.getAttribute('aria-label') || '').startsWith(what) || b.title === what)
       || all.find(b => b.textContent.trim().startsWith(what));
if (!b) return 'none of: ' + all.map(b => b.getAttribute('aria-label') || b.title
                                          || b.textContent.trim().slice(0, 30)).join(' | ');
b.click(); return 'clicked';
"""


class Screens:
    def __init__(self, bench):
        self.bench, self.n = bench, 0

    def click(self, what, wait=1.0):
        got = self.bench.js(CLICK, what)
        if got != "clicked":
            raise AssertionError(f"no button {what!r}, {got}")
        time.sleep(wait)

    def shot(self, name):
        self.n += 1
        # A notice about the made-up TIDAL session, not about these screens.
        self.bench.js("for (const e of document.querySelectorAll('body *'))"
                      "if (e.children.length === 0 && e.textContent.startsWith('Old sign-in'))"
                      "e.parentElement.style.visibility = 'hidden'")
        path = self.bench.dir / f"{self.n:02d}-{name}.png"
        self.bench.screenshot(path)
        print(path.name, flush=True)

    def settings(self):
        self.bench.js("window.dispatchEvent(new CustomEvent('sone:open-settings',"
                      "{detail: 'spotify'}))")
        time.sleep(1)

    def close(self):
        self.bench.js("document.dispatchEvent(new KeyboardEvent('keydown',"
                      "{key: 'Escape', bubbles: true}))")
        time.sleep(0.7)


def answer_the_browser(bench):
    """The user agreeing on Spotify's page, which the container cannot open."""
    log = bench.dir / "opened.txt"
    url = wait_for("the browser", lambda: log.exists() and log.read_text().strip(), 15)
    asked = urllib.parse.parse_qs(urllib.parse.urlparse(url).query)
    back = asked["redirect_uri"][0] + "?" + urllib.parse.urlencode(
        {"code": "test", "state": asked["state"][0]})
    urllib.request.urlopen(back, timeout=10).read()


def start_from_a_track(bench, s):
    """A click in a playlist plays that playlist from there, on this device."""
    bench.js("[...document.querySelectorAll('body *')].find(e =>"
             " e.children.length === 0 && e.textContent === 'Test playlist 2').click()")
    time.sleep(2)
    s.click("Play Test signal 5", 0)
    track = "spotify:track:" + "t" * 19 + "005"
    wait_for("the chosen track", lambda: bench.spotify()["playback"]["item"]["uri"] == track, 10)
    wait_for("its sound", lambda: bench.spotify()["active"], 10)
    asked = json.loads((bench.dir / "started.json").read_text())
    if asked != {"context_uri": "spotify:playlist:" + "p" * 19 + "002", "offset": {"uri": track}}:
        raise AssertionError(asked)
    if "this track only" in bench.js("return document.body.innerText"):
        raise AssertionError("it was not started within the playlist")
    print("a playlist starts at the chosen track", flush=True)
    s.shot("playlist-from-a-track")
    s.click("Go back")
    s.click("Spotify, ")


def qualities(bench, s):
    """Every level Spotify can report, changed while the track plays."""
    def report(tier, depth=None, **more):
        bench.phone("test_show", quality={"tier": tier, "source_bit_depth": depth}, **more)
        time.sleep(0.7)

    def bar():
        return bench.js("return document.querySelector('.player-bar').innerText")

    for tier, depth, shown in [
        ("low", None, "~24 kbit/s"), ("normal", None, "~96 kbit/s"),
        ("high", None, "~160 kbit/s"), ("very_high", None, "~320 kbit/s"),
        ("lossless", None, "bit depth pending"), ("lossless", 16, "16-BIT/44.1 kHz"),
        ("lossless", 24, "24-BIT/44.1 kHz"), ("unknown", None, "NOT REPORTED"),
    ]:
        report(tier, depth)
        if shown not in bar():
            raise AssertionError(f"{tier}: the player bar says {bar()!r}")
        s.shot(f"quality-{tier.replace('_', '-')}{f'-{depth}' if depth else ''}")
    report("high")
    s.click("~160 kbit/s")
    s.shot("signal-path-high")
    s.click("SEE THE FULL PATH")
    s.shot("signal-path-high-full")
    s.close()
    bench.resize(900, 700)
    s.shot("quality-high-narrow")
    report("lossless", 24)
    s.shot("quality-lossless-24-narrow")
    bench.resize(1200, 800)
    report("high", item={"uri": "spotify:media:0123456789", "entity_type": "unknown"})
    if "Between tracks" not in bar():
        raise AssertionError(bar())
    s.shot("between-tracks")
    report("lossless", 24)


def main():
    binary, folder = sys.argv[1:]
    bench = Bench(binary, folder, scale=2, env={"FAKE_SIGNED_OUT": "1"})
    # What opens web pages: here, only notes them down.
    opener = bench.dir / "tools/xdg-open"
    opener.write_text(f'#!/bin/sh\necho "$1" > {bench.dir}/opened.txt\n')
    opener.chmod(0o755)
    bench.env["PATH"] = f"{bench.dir}/tools:{os.environ['PATH']}"
    tls = bench.dir / "tls"
    tls.mkdir()
    bench.env["SSL_CERT_FILE"] = str(tls / "ca.pem")
    s = Screens(bench)
    try:
        bench.spawn("web", sys.executable, "-B", str(HERE / "fake_tidal.py"), str(tls))
        wait_for("the fake services", (tls / "ready").exists, 60)
        bench.start()
        time.sleep(2)
        s.shot("first-start")
        bench.call("import_session", clientId="test", clientSecret="", refreshToken="test",
                   accessToken="test")
        bench.js("location.reload()")
        time.sleep(4)
        s.click("Spotify, ")
        s.shot("page-soloist-missing")
        s.settings()
        s.shot("settings-soloist-missing")
        s.close()
        bench.install_soloist()
        bench.quit_app()
        bench.launch()
        time.sleep(4)
        s.settings()
        s.shot("settings-key-needed")
        bench.call("spotify_save_key", key="not-a-real-key")
        time.sleep(2)
        s.shot("settings-sign-in-from-the-phone")
        s.close()
        s.click("Spotify, ")
        s.shot("page-sign-in-from-the-phone")
        os.kill(int((bench.soloist_dir / "soloist/soloist.pid").read_text()), 10)
        wait_for("Soloist", lambda: bench.spotify()["playback"]["loggedIn"])
        time.sleep(1)
        s.shot("page-ready-without-library")
        s.settings()
        s.shot("settings-ready")
        s.close()
        bench.js("window.__TAURI_INTERNALS__.invoke('spotify_catalog_connect',"
                 "{clientId: '0123456789abcdef0123456789abcdef'})"
                 ".then(v => window.connected = v, e => window.connected = {error: e})")
        answer_the_browser(bench)
        print(wait_for("the library", lambda: bench.js("return window.connected || null")))
        bench.js("location.reload()")
        time.sleep(4)
        bench.call("spotify_play", uri="spotify:track:" + "t" * 19 + "001")
        time.sleep(3)
        s.click("Spotify, ")
        time.sleep(1)
        s.shot("page-library-playing")
        qualities(bench, s)
        start_from_a_track(bench, s)
        s.click("TIDAL, ")
        s.shot("switcher-tidal-shown-spotify-playing")
    finally:
        bench.stop()


if __name__ == "__main__":
    main()
