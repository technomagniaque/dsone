#!/usr/bin/env python3
"""Handing the engine over, and everything that can go away under dsone.

scenarios.py BINARY FOLDER [name ...]"""

import json
import os
import pathlib
import signal
import subprocess
import sys
import time
import traceback

from bench import HERE, RATE, Bench, Card, Desktop, now, wait_for

URI = "spotify:track:" + "t" * 19
TIDAL = {"id": 200, "title": "Tidal 200", "duration": 240, "audioQuality": "LOSSLESS",
         "artist": {"id": 1, "name": "Someone"}, "artists": [{"id": 1, "name": "Someone"}],
         "album": {"id": 1, "title": "Album", "cover": None}, "trackNumber": 1, "volumeNumber": 1}


def heard(card, track, since, frames=RATE):
    """Waits until `track` plays, intact, for `frames` frames in a row."""
    return wait_for(f"track {track}", lambda: next(
        (p for p in card.pieces(since) if p[2] == track and p[1] >= frames), None), 15, 0.1)


def play_spotify(bench, card, n):
    mark = card.total()
    bench.call("spotify_play", uri=f"{URI}{n:03d}")
    return heard(card, n, mark)


def play_tidal(bench, card, n):
    mark = card.total()
    bench.call("play_tidal_track", trackId=n, useTrackGain=True)
    return heard(card, n, mark)


def silent(card, seconds=1.0):
    """Nothing but silence, or a stopped card, for this long."""
    mark = card.total()
    time.sleep(seconds)
    return not any(p[2] != -1 for p in card.pieces(mark))


def soloist_status(bench):
    return bench.spotify()["playback"]["status"]


def order(card, since):
    out = []
    for p in card.pieces(since):
        if p[2] != -1 and (not out or out[-1] != p[2]):
            out.append(p[2])
    return out


# --- scenarios: each returns what it saw, and raises when dsone is wrong ---

def handover(bench, card):
    """TIDAL, Spotify, TIDAL, Spotify: one at a time, every frame intact."""
    mark = card.total()
    play_tidal(bench, card, 200)
    play_spotify(bench, card, 1)
    play_tidal(bench, card, 201)
    wait_for("Soloist paused", lambda: soloist_status(bench) == "paused", 5)
    assert not bench.spotify()["active"]
    time.sleep(2)
    play_spotify(bench, card, 2)
    got = order(card, mark)
    assert got == [200, 1, 201, 2], got
    return got


def phone_takes_over(bench, card):
    """Pressing play in the Spotify app while TIDAL plays."""
    play_spotify(bench, card, 3)
    play_tidal(bench, card, 200)
    wait_for("Soloist paused", lambda: soloist_status(bench) == "paused", 5)
    time.sleep(1)
    mark = card.total()
    bench.phone("play")
    p = heard(card, 3, mark)
    return {"resumed_at_s": round(p[3] / RATE, 1)}


def long_pause(bench, card):
    """Paused in the Spotify app for longer than any network timeout."""
    play_spotify(bench, card, 4)
    bench.phone("pause")
    time.sleep(1)
    assert silent(card)
    before = [p for p in card.pieces() if p[2] == 4][-1]
    time.sleep(20)
    mark = card.total()
    bench.phone("play")
    p = heard(card, 4, mark)
    # What was still on its way plays first, in a piece of its own.
    played = sum(q[1] for q in card.pieces(mark) if q[2] == 4 and q[0] < p[0])
    end = mark if before[0] + before[1] >= mark else before[0] + before[1]
    skipped = p[3] - before[3] - (end - before[0]) - played
    assert skipped <= 1024, skipped  # One cycle, cut short by the pause itself.
    return {"skipped_frames": skipped}


def resume_other_queue(bench, card):
    """The interface: TIDAL's queue waits while Spotify plays, then resumes."""
    if not getattr(bench, "queue_loaded", False):
        bench.call("save_playback_queue", snapshotJson=json.dumps({
            "currentTrack": TIDAL, "queue": [TIDAL | {"id": 201, "title": "Tidal 201"}],
            "history": [], "manualQueue": [], "originalQueue": None, "playbackSource": None,
            "contextSource": None, "service": "tidal", "waiting": {}}))
        bench.js("localStorage.removeItem('sone.playback-state.v1'); location.reload()")
        time.sleep(4)
        bench.queue_loaded = True
    play_spotify(bench, card, 5)
    time.sleep(1)
    bench.js("document.querySelector('[title=\"Play queue\"]').click()")
    find = ("return [...document.querySelectorAll('button')]"
            ".find(b => /Resume$/.test(b.textContent.trim()))")
    text = wait_for("the waiting queue", lambda: bench.js(find + "?.textContent"), 10)
    bench.screenshot(bench.dir / "queue.png")
    mark = card.total()
    bench.js(find + ".click()")
    heard(card, 200, mark)
    wait_for("Soloist paused", lambda: soloist_status(bench) == "paused", 5)
    bench.screenshot(bench.dir / "queue-resumed.png")
    return text


def back(bench, seconds):
    """Spotify is there again, with nobody asking for it."""
    wait_for("Soloist", lambda: bench.spotify()["playback"]["loggedIn"], seconds)
    assert bench.spotify()["error"] is None


def soloist_dies(bench, card):
    """Soloist crashes while playing: silence, a clear message, and it comes back
    by itself, silent. Turned off by the user, it stays off."""
    play_spotify(bench, card, 6)
    pid = int((bench.soloist_dir / "soloist/soloist.pid").read_text())
    os.kill(pid, signal.SIGKILL)
    error = wait_for("the message", lambda: bench.spotify()["error"], 10)
    assert error == "Soloist stopped", error
    time.sleep(1)
    assert silent(card) and not bench.spotify()["active"]
    back(bench, 20)
    assert silent(card) and not bench.spotify()["active"]
    play_tidal(bench, card, 200)
    play_spotify(bench, card, 7)

    os.kill(int((bench.soloist_dir / "soloist/soloist.pid").read_text()), signal.SIGKILL)
    wait_for("the message", lambda: bench.spotify()["error"], 10)
    bench.call("spotify_set_enabled", enabled=False)
    time.sleep(8)
    assert bench.spotify()["phase"] == "stopped"
    bench.call("spotify_set_enabled", enabled=True)
    back(bench, 20)
    return error


def start_after_giving_up(bench, card):
    """Soloist cannot start for so long that dsone gives up. Started again by the
    user, it is looked after as before."""
    binary = bench.soloist_dir / "bin/soloist"
    aside = binary.with_name("aside")
    binary.rename(aside)
    os.kill(int((bench.soloist_dir / "soloist/soloist.pid").read_text()), signal.SIGKILL)
    time.sleep(135)  # The seven tries take 128 s.
    aside.rename(binary)
    time.sleep(3)
    assert not bench.spotify()["playback"]["loggedIn"]
    bench.call("spotify_start")
    back(bench, 20)
    os.kill(int((bench.soloist_dir / "soloist/soloist.pid").read_text()), signal.SIGKILL)
    wait_for("the message", lambda: bench.spotify()["error"], 10)
    back(bench, 20)


def pipewire_restarts(bench, card):
    """PipeWire goes away and comes back while Spotify plays."""
    play_spotify(bench, card, 8)
    for p in (bench.pulse, bench.wireplumber, bench.pipewire):
        os.killpg(p.pid, signal.SIGTERM)
        p.wait(10)
    error = wait_for("the message", lambda: bench.spotify()["error"], 10)
    time.sleep(1)
    assert silent(card) and not bench.spotify()["active"]
    time.sleep(6)  # Long enough for a first try to fail.
    bench.start_pipewire()
    play_tidal(bench, card, 201)
    back(bench, 40)
    play_spotify(bench, card, 9)
    return error


def card_taken(bench, card):
    """Another program holds the sound card: dsone plays on the desktop's output
    meanwhile, then takes the card back (when set to retry on each track)."""
    bench.exclusive(500, afterFallback="retryEachTrack")
    play_tidal(bench, card, 200)
    bench.call("stop_track")
    time.sleep(1.5)
    desktop = Desktop(bench)
    other = subprocess.Popen(["aplay", "-q", "-D", "testcard", "-f", "S32_LE", "-r", str(RATE),
                              "-c", "2", "/dev/zero"], env=bench.env, stderr=subprocess.PIPE)
    try:
        time.sleep(1)
        assert other.poll() is None, other.stderr.read()
        bench.call("spotify_play", uri=URI + "011")
        heard(desktop, 11, 0)
        assert 11 not in order(card, 0)
    finally:
        other.terminate()
        other.wait(5)
    play_spotify(bench, card, 12)
    assert 12 not in order(desktop, 0)
    return "played on the desktop's output, then on the card"


ALL = [handover, phone_takes_over, long_pause, resume_other_queue, soloist_dies,
       start_after_giving_up, pipewire_restarts, card_taken]


def main():
    binary, folder, *names = sys.argv[1:]
    bench = Bench(binary, folder, env={"FAKE_TRACK_SECONDS": "1200", "FAKE_SKIP_MS": "100"},
                  rate=RATE)
    tls = bench.dir / "tidal"
    tls.mkdir()
    bench.env["SSL_CERT_FILE"] = str(tls / "ca.pem")
    results = {}
    try:
        bench.spawn("tidal", sys.executable, "-B", str(HERE / "fake_tidal.py"), str(tls))
        wait_for("the fake TIDAL", (tls / "ready").exists, 60)
        bench.install_soloist()
        bench.start()
        bench.call("import_session", clientId="test", clientSecret="", refreshToken="test",
                   accessToken="test")
        bench.call("spotify_save_key", key="not-a-real-key")
        wait_for("Soloist", lambda: bench.spotify()["playback"]["loggedIn"])
        card = Card(bench)
        bench.exclusive(500)
        for test in ALL:
            if names and test.__name__ not in names:
                continue
            t = now()
            try:
                results[test.__name__] = {"ok": True, "saw": test(bench, card)}
            except Exception as e:  # noqa: BLE001 - reported, and the others still run
                traceback.print_exc()
                results[test.__name__] = {"ok": False, "why": str(e)[:300],
                                          "state": bench.spotify()}
            results[test.__name__]["seconds"] = round(now() - t)
            print(test.__name__, json.dumps(results[test.__name__]), flush=True)
    finally:
        bench.stop()
        pathlib.Path(folder, "results.json").write_text(json.dumps(results, indent=1))
    sys.exit(not all(r["ok"] for r in results.values()))


if __name__ == "__main__":
    main()
