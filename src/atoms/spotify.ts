import { atom } from "jotai";
import type { SpotifyState } from "../api/spotify";
import type { Track } from "../types";

export const EMPTY_SPOTIFY_STATE: SpotifyState = {
  supported: false,
  phase: "missing",
  version: null,
  daysLeft: null,
  deviceName: "",
  enabled: false,
  error: null,
  active: false,
  playback: {
    loggedIn: false,
    isActive: false,
    status: "idle",
    item: null,
    context: null,
    position: { positionMs: 0, timestampMs: 0, speed: 0 },
    quality: { tier: "unknown", bitDepth: null },
    volume: null,
    shuffle: false,
    repeat: "off",
    upcoming: [],
  },
  exact: null,
  lostFrames: 0,
};

/** Mirror of the backend's Spotify engine. */
export const spotifyStateAtom = atom<SpotifyState>(EMPTY_SPOTIFY_STATE);

/** The TIDAL or Deezer track that was current when Spotify took the player.
 *  Their queue and history stay in their own atoms, untouched: Spotify's queue
 *  lives in Soloist. */
export const parkedTrackAtom = atom<Track | null>(null);
