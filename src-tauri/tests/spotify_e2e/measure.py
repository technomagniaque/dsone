#!/usr/bin/env python3
"""Bit-exactness, losses and delays through the whole of dsone.

measure.py BINARY FOLDER [--minutes 10] [--buffers 100,500,1000] [--card "pause 0"]
"""

import argparse
import json
import pathlib
import statistics
import time

from bench import RATE, Bench, Card, Desktop, now, wait_for

URI = "spotify:track:" + "t" * 19


def show(pieces):
    return [(n, "silence" if t == -1 else "BROKEN" if t == -2 else t, i) for _, n, t, i in pieces]


def playing(bench, card):
    before = card.total()
    return wait_for("sound", lambda: card.total() > before + RATE // 2, 15)


def delay(bench, card, action, target, tries=6):
    """Time from the command to the first frame `target` accepts, and what is
    missing at its start. `target` maps (track, index) to the frame expected
    first, or None."""
    out = []
    for k in range(tries):
        time.sleep(1.7 + 0.13 * k)
        mark, t0 = card.total(), now()
        action(k)
        t0, returned = bench.sent, now() - bench.sent

        def heard():
            for p in card.pieces(mark):
                if p[2] >= 0 and target(k, p) is not None and p[1] > 200:
                    return p
            return None

        p = wait_for("the new sound", heard, 15, 0.1)
        # Old sound still heard once the command has returned.
        stale = sum(q[1] for q in card.pieces(mark)
                    if q[0] < p[0] and q[2] >= 0 and (card.time_of(q[0]) or 0) > t0 + returned)
        out.append({
            "ms": round((card.time_of(p[0]) - t0) * 1000),
            "command_ms": round(returned * 1000),
            "missing_ms": round((p[3] - target(k, p)) * 1000 / RATE),
            "old_sound_ms": round(stale * 1000 / RATE),
        })
    return out


def summary(rows):
    return {k: [min(r[k] for r in rows), round(statistics.median(r[k] for r in rows)),
                max(r[k] for r in rows)] for k in rows[0]}


def pauses(bench, card, tries=6):
    out = []
    for k in range(tries):
        time.sleep(1.5 + 0.11 * k)
        t0, mark = now(), card.total()
        bench.call("pause_track")
        t0 = bench.sent
        time.sleep(1.6)
        stop = card.last_sound_before_pause(t0)
        # A card without pause keeps running on silence: look at the sound.
        sound = [p for p in card.pieces(mark) if p[2] >= 0]
        last = card.time_of(sound[-1][0] + sound[-1][1] - 1) if sound else t0
        at = card.total()
        bench.call("resume_track")
        t1 = bench.sent
        p = wait_for("sound after the pause",
                     lambda: next((p for p in card.pieces(at) if p[2] >= 0 and p[1] > 200), None))
        before = sound[-1][3] + sound[-1][1] if sound else None
        out.append({
            "pause_ms": round(((stop if stop and not sound else last) - t0) * 1000),
            "resume_ms": round((card.time_of(p[0]) - t1) * 1000) if card.time_of(p[0]) else -1,
            "skipped_ms": round((p[3] - before) * 1000 / RATE) if before else 0,
        })
    return out


def one_buffer(bench, card, ms):
    if ms:
        bench.exclusive(ms)
    t0, mark = now(), card.total()
    bench.call("spotify_play", uri=URI + "001")
    t0 = bench.sent
    p = wait_for("the first sound",
                 lambda: next((p for p in card.pieces(mark) if p[2] == 1 and p[1] > 200), None))
    result = {"buffer_ms": ms, "start_ms": round((card.time_of(p[0]) - t0) * 1000),
              "start_missing_ms": round(p[3] * 1000 / RATE)}
    result["pause"] = summary(pauses(bench, card))
    track = lambda: bench.spotify()["playback"]["item"]["name"].split()[-1]
    first = int(track())
    result["next"] = summary(delay(
        bench, card, lambda k: bench.call("spotify_next"),
        lambda k, p: 0 if p[2] == first + 1 + k else None))
    result["seek"] = summary(delay(
        bench, card, lambda k: bench.call("seek_track", positionSecs=100.0 + 50 * k),
        lambda k, p: (100 + 50 * k) * RATE if 0 <= p[3] - (100 + 50 * k) * RATE < 5 * RATE
        else None))
    return result


def from_the_app(bench, card, times=1):
    """Jumps made in the Spotify app: from Soloist's report to the sound."""
    # What the phone sends, `left` jumps before the last; where the last one lands.
    out = {}
    for name, jump, at in [
        ("restart", lambda left: bench.phone("seek", position_ms=left * 9000), 0),
        ("middle", lambda left: bench.phone("seek", position_ms=90_000 + left * 9000), 90 * RATE),
        ("next", lambda left: bench.phone("skip_next"), 0),
        ("previous", lambda left: bench.phone("skip_prev"), 0),
    ]:
        rows = []
        for k in range(5):
            time.sleep(2.3 + 0.13 * k)
            mark = card.total()
            for left in reversed(range(times)):
                jump(left)
                time.sleep(0.25 if times > 1 else 0.05)
            done = [e for e in bench.soloist_log() if "heard" in e][-1]
            new = lambda p: p[2] == done["heard"] and 0 <= p[3] - at < RATE // 2 and p[1] > 200
            p = wait_for("the new sound", lambda: next(
                (p for p in reversed(card.pieces(mark))
                 if new(p) and (card.time_of(p[0]) or 0) > done["t"]), None), 15, 0.1)
            rows.append({"after_report_ms": round((card.time_of(p[0]) - done["t"]) * 1000),
                         "missing_ms": round((p[3] - at) * 1000 / RATE)})
        out[name] = summary(rows)
    return out


def watch(bench, card, minutes):
    """Soloist must keep the pace of the card, and never run ahead of it."""
    end = now() + minutes * 60
    seen = []
    while now() < end:
        time.sleep(min(5, max(0, end - now())))
        if a := bench.ahead(card):
            seen.append((now(), *a))
    seen = seen[1:] if len(seen) > 2 else seen
    rises = [(b[0] - a[0], b[1] - a[1]) for a, b in zip(seen, seen[1:]) if b[1] > a[1]]
    return {
        "ahead_s": [round(f(a for _, _, a in seen), 2) for f in (min, max)],
        "track_time_per_second": round(sum(r[1] for r in rises) / sum(r[0] for r in rises), 3)
        if rises else None,
    }


def endurance(bench, card, minutes):
    bench.exclusive(500)
    bench.call("spotify_play", uri=URI + "050")
    mark = card.total()
    playing(bench, card)
    pace = watch(bench, card, minutes)
    pieces = card.pieces(mark)
    good = [p for p in pieces if p[2] >= 50]
    # Track changes on their own must be sample-exact too.
    joined = all(b[0] == a[0] + a[1] and (b[2], b[3]) == (a[2] + 1, 0)
                 for a, b in zip(good, good[1:]))
    state = bench.spotify()
    return {
        **pace,
        "minutes": round(sum(p[1] for p in good) / RATE / 60, 2),
        "tracks": len(good),
        "broken_frames": sum(p[1] for p in pieces if p[2] == -2),
        "without_gap": joined,
        "from_first_frame": good[0][3] == 0,
        "underruns": sum(e == "xrun" for t, e, n in card.events() if n > mark),
        "dsone_says_exact": state["exact"],
        "dsone_lost_frames": state["lostFrames"],
        "pieces": show(pieces)[:12],
    }


def desktop_endurance(bench, card, minutes):
    """Losses on the desktop's output: every frame is there, once."""
    bench.call("spotify_play", uri=URI + "050")
    mark = card.total()
    pace = watch(bench, card, minutes)
    pieces = card.pieces(mark)
    good = [p for p in pieces if p[2] >= 50]
    return {
        **pace,
        "minutes": round(sum(p[1] for p in good) / RATE / 60, 2),
        "holes": sum(not (b[0] == a[0] + a[1] and (b[2], b[3]) in
                          ((a[2], a[3] + a[1]), (a[2] + 1, 0)))
                     for a, b in zip(good, good[1:])),
        "broken_frames": sum(p[1] for p in pieces if p[2] == -2),
        "dsone_lost_frames": bench.spotify()["lostFrames"],
        "pieces": show(pieces)[:12],
    }


def main():
    a = argparse.ArgumentParser()
    a.add_argument("binary")
    a.add_argument("folder")
    a.add_argument("--minutes", type=float, default=10)
    a.add_argument("--buffers", default="100,500,1000")
    a.add_argument("--card", default="")
    a.add_argument("--desktop", action="store_true", help="the normal output, not the card")
    a.add_argument("--skip-ms", default="0")
    a.add_argument("--track-seconds", default="1200")
    a.add_argument("--load", type=int, default=0, help="busy processes during --minutes")
    a.add_argument("--remote", action="store_true", help="jumps made in the Spotify app")
    o = a.parse_args()
    bench = Bench(o.binary, o.folder, card=o.card, rate=RATE if o.desktop else 48000, env={
        "FAKE_SKIP_MS": o.skip_ms, "FAKE_TRACK_SECONDS": o.track_seconds})
    results = {}
    try:
        bench.install_soloist()
        bench.start()
        bench.call("spotify_save_key", key="not-a-real-key")
        wait_for("Soloist", lambda: bench.spotify()["playback"]["loggedIn"])
        card = Desktop(bench) if o.desktop else Card(bench)
        results["delays"] = []
        if o.desktop and o.buffers:
            o.buffers = "0"
        for ms in filter(None, o.buffers.split(",")):
            results["delays"].append(one_buffer(bench, card, int(ms)))
            print(json.dumps(results["delays"][-1]), flush=True)
        if o.remote:
            if not o.desktop:
                bench.exclusive(500)
            bench.call("spotify_play", uri=URI + "010")
            playing(bench, card)
            for times in (1, 5):
                results[f"remote_x{times}"] = from_the_app(bench, card, times)
                print(f"remote_x{times}", json.dumps(results[f"remote_x{times}"]), flush=True)
        for _ in range(o.load if o.minutes else 0):
            bench.spawn("load", "sh", "-c", "while :; do :; done")
        if o.minutes:
            results["endurance"] = (desktop_endurance if o.desktop else endurance)(bench, card, o.minutes)
            print(json.dumps(results["endurance"]), flush=True)
    finally:
        bench.stop()
        pathlib.Path(o.folder, "results.json").write_text(json.dumps(results, indent=1))


if __name__ == "__main__":
    main()
