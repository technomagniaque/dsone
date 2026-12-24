import { beforeEach, describe, expect, it, vi } from "vitest";
import { createStore } from "jotai";
import type { SpotifyItem, SpotifyState } from "../api/spotify";
import {
  currentTrackAtom,
  historyAtom,
  isPlayingAtom,
  manualQueueAtom,
  queueAtom,
  streamInfoAtom,
  userPausedAtom,
} from "../atoms/playback";
import {
  EMPTY_SPOTIFY_STATE,
  parkedTrackAtom,
  spotifyStateAtom,
} from "../atoms/spotify";
import { currentVideoAtom } from "../atoms/video";
import type { QueuedTrack, Track } from "../types";
import { getInterpolatedPosition } from "./playbackPosition";
import {
  applySpotifyState,
  leaveSpotify,
  ownCurrentTrack,
  spotifyStreamInfo,
  spotifyTrack,
} from "./spotifySession";

vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn(async () => 0) }));

const item = (over: Partial<SpotifyItem> = {}): SpotifyItem => ({
  uri: "spotify:track:2JRo0gjbX4GrCqBYdRohoo",
  kind: "track",
  name: "My Song",
  artists: [
    { uri: "spotify:artist:1", name: "A" },
    { uri: "", name: "B" },
  ],
  album: { uri: "spotify:album:1", name: "Album" },
  cover: "https://i.scdn.co/image/large",
  durationMs: 210_500,
  explicit: true,
  ...over,
});

const state = (
  active: boolean,
  playback: Partial<SpotifyState["playback"]> = {},
): SpotifyState => ({
  ...EMPTY_SPOTIFY_STATE,
  active,
  phase: "running",
  playback: {
    ...EMPTY_SPOTIFY_STATE.playback,
    loggedIn: true,
    status: "playing",
    item: item(),
    ...playback,
  },
});

const tidal = { id: 7, title: "T", duration: 10 } as Track;
const queued = { id: 8, title: "Q", duration: 10, _qid: "q" } as QueuedTrack;

let store: ReturnType<typeof createStore>;
beforeEach(() => {
  store = createStore();
  store.set(currentTrackAtom, tidal);
  store.set(queueAtom, [queued]);
  store.set(historyAtom, [{ ...tidal, id: 6 }]);
  store.set(manualQueueAtom, [{ ...queued, id: 9, _qid: "m" }]);
});

const desk = () => [
  store.get(queueAtom),
  store.get(historyAtom),
  store.get(manualQueueAtom),
];

describe("spotifyTrack", () => {
  it("keeps the URI and never offers an id another service could look up", () => {
    const t = spotifyTrack(item());
    expect(t.provider).toBe("spotify");
    expect(t.uri).toBe("spotify:track:2JRo0gjbX4GrCqBYdRohoo");
    expect(Number.isSafeInteger(t.id)).toBe(true);
    expect(t.duration).toBe(210.5);
    expect(t.album?.id).toBe(0);
    expect(t.artists?.map((a) => a.name)).toEqual(["A", "B"]);
  });

  it("gives the same id to the same URI, and another id to another one", () => {
    expect(spotifyTrack(item()).id).toBe(spotifyTrack(item()).id);
    expect(spotifyTrack(item({ uri: "spotify:track:x" })).id).not.toBe(
      spotifyTrack(item()).id,
    );
  });
});

describe("spotifyStreamInfo", () => {
  it("shows what Soloist reports, not a guess", () => {
    const q = (tier: string, bitDepth: number | null) =>
      spotifyStreamInfo({
        ...state(true).playback,
        quality: { tier, bitDepth },
      });
    expect(q("lossless", 24)).toMatchObject({
      bitDepth: 24,
      sampleRate: 44100,
      audioQuality: "HI_RES_LOSSLESS",
    });
    expect(q("lossless", 16).audioQuality).toBe("LOSSLESS");
    expect(q("very_high", null)).toMatchObject({ audioQuality: "HIGH" });
    // Soloist names no codec, and hands over decoded samples.
    expect(q("lossless", 24).codec).toBeUndefined();
    expect(q("very_high", null).codec).toBeUndefined();
    expect(q("unknown", null).audioQuality).toBeUndefined();
  });
});

describe("applySpotifyState", () => {
  it("takes the player and leaves the other service's queue alone", () => {
    const before = desk();
    applySpotifyState(store, state(true));
    expect(store.get(currentTrackAtom)?.provider).toBe("spotify");
    expect(store.get(isPlayingAtom)).toBe(true);
    expect(store.get(parkedTrackAtom)).toBe(tidal);
    expect(ownCurrentTrack(store)).toBe(tidal);
    expect(desk()).toEqual(before);
  });

  it("gives the player back when Spotify stops", () => {
    applySpotifyState(store, state(true));
    applySpotifyState(store, state(false, { status: "idle", item: null }));
    expect(store.get(currentTrackAtom)).toBe(tidal);
    expect(store.get(parkedTrackAtom)).toBeNull();
    expect(store.get(isPlayingAtom)).toBe(false);
    expect(store.get(streamInfoAtom)).toBeNull();
  });

  it("follows pause, resume and the next track", () => {
    applySpotifyState(store, state(true));
    applySpotifyState(store, state(true, { status: "paused" }));
    expect(store.get(isPlayingAtom)).toBe(false);
    expect(store.get(userPausedAtom)).toBe(true);
    applySpotifyState(store, state(true, { status: "playing" }));
    expect(store.get(isPlayingAtom)).toBe(true);
    const next = item({ uri: "spotify:track:next", name: "Next" });
    applySpotifyState(store, state(true, { item: next }));
    expect(store.get(currentTrackAtom)?.title).toBe("Next");
    expect(store.get(parkedTrackAtom)).toBe(tidal);
  });

  it("does not come back over a track the user just started elsewhere", () => {
    applySpotifyState(store, state(true));
    leaveSpotify(store);
    const chosen = { ...tidal, id: 55 };
    store.set(currentTrackAtom, chosen);
    // The backend has not let go yet: late reports still say "active".
    applySpotifyState(
      store,
      state(true, {
        position: { positionMs: 9, timestampMs: 1, speed: 1 },
      }),
    );
    expect(store.get(currentTrackAtom)).toBe(chosen);
  });

  it("takes the player again on a later, real start", () => {
    applySpotifyState(store, state(true));
    leaveSpotify(store);
    applySpotifyState(store, state(false, { status: "paused" }));
    applySpotifyState(store, state(true));
    expect(store.get(currentTrackAtom)?.provider).toBe("spotify");
    expect(store.get(parkedTrackAtom)).toBe(tidal);
  });

  it("starts from where the phone was", () => {
    applySpotifyState(
      store,
      state(true, {
        position: { positionMs: 90_000, timestampMs: Date.now(), speed: 0 },
      }),
    );
    expect(getInterpolatedPosition()).toBeCloseTo(90, 0);
  });

  it("closes a video first: one sound at a time", () => {
    store.set(currentVideoAtom, { id: 1 } as never);
    applySpotifyState(store, state(true));
    expect(store.get(currentVideoAtom)).toBeNull();
  });

  it("mirrors the state even when another service plays", () => {
    const s = state(false, { status: "paused" });
    applySpotifyState(store, s);
    expect(store.get(spotifyStateAtom)).toBe(s);
    expect(store.get(currentTrackAtom)).toBe(tidal);
  });
});
