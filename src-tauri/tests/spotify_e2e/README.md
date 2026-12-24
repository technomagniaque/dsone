# Spotify, end to end

The real dsone in a throwaway container: PipeWire, a virtual screen, a **fake**
Soloist and an ALSA card that records what it plays. Every frame of the test
signal says which track and position it comes from, so a changed, lost or
repeated frame shows in the recording. No Spotify account, key or sound card is
needed, and nothing of the host is touched.

It proves what dsone does with the audio. It does not prove how the real
Soloist, or a real DAC, behaves.

```sh
docker build -t dsone-e2e src-tauri/tests/spotify_e2e
# in the container, with dsone at $BIN, built by
# `pnpm tauri build --no-bundle --features spotify`
# (TAURI_AUTOMATION is set by the bench):
python3 src-tauri/tests/spotify_e2e/measure.py $BIN /tmp/a --minutes 10 --track-seconds 95 --buffers=
python3 src-tauri/tests/spotify_e2e/measure.py $BIN /tmp/b --minutes 0 --skip-ms 300
python3 src-tauri/tests/spotify_e2e/measure.py $BIN /tmp/c --minutes 2 --desktop --buffers= --track-seconds 40
python3 src-tauri/tests/spotify_e2e/scenarios.py $BIN /tmp/d
```

The folder must not exist yet. `scenarios.py` plays a fake TIDAL: run the
container with `--network none --shm-size 1g` and
`--add-host NAME.tidal.com:127.0.0.1` for `api`, `auth` and `openapi`. `screens.py` also needs `api.spotify.com` and
`accounts.spotify.com`; it also checks that a playlist starts at a chosen
track.

| File | Role |
| --- | --- |
| `bench.py` | starts everything and drives dsone through WebDriver |
| `measure.py` | bit-exactness, losses, delays (`--desktop`: normal output) |
| `scenarios.py` | hand-over between services, crashes, busy card |
| `fake_soloist.py`, `fake_sound.c` | Soloist's commands, reports and sound |
| `fake_tidal.py` | the few TIDAL answers playback needs |
| `screens.py` | pictures of the Spotify screens, scale 2 |
| `test_card.c` | the recording card: own clock (`ppm`), busy, underruns, pause |
| `signal.h`, `signal_check.py` | the signal and its decoder |

## Known limits

- Starting again a track that is already within its first 150 ms changes
  neither track nor position: dsone cannot tell when Soloist is done, and stays
  silent for the 1.5 s limit before it goes on.
- A card without hardware pause plays out its ALSA buffer when paused.
- On the normal output, the old and the new track overlap for about 46 ms at a
  skip, and one PipeWire cycle (23 ms) is skipped after a pause.
- After a crash of Soloist or PipeWire, Spotify comes back by itself but stays
  silent: another device may have taken over meanwhile. dsone tries seven times
  over about two minutes, then leaves the Start button.
