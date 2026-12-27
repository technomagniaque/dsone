import type { createStore } from "jotai";
import type {
  SpotifyItem,
  SpotifyPlayback,
  SpotifyState,
} from "../api/spotify";
import {
  currentTrackAtom,
  isPlayingAtom,
  streamInfoAtom,
  userPausedAtom,
} from "../atoms/playback";
import { parkedTrackAtom, spotifyStateAtom } from "../atoms/spotify";
import {
  currentVideoAtom,
  videoExpandedAtom,
  videoPlayingAtom,
  videoStreamAtom,
} from "../atoms/video";
import type { Lyrics, StreamInfo, Track } from "../types";
import { notifySeek } from "./playbackPosition";
import { isSpotify } from "./provider";
import { spotifyQuality } from "./spotifyQuality";

/** Soloist gives no lyrics. */
export const NO_LYRICS: Lyrics = { isRightToLeft: false };

type Store = ReturnType<typeof createStore>;

/** A number for lists and comparisons (FNV-1a, 52 bits). It means nothing to
 *  any service: the URI is the real identifier. */
function localId(uri: string): number {
  let a = 0x811c9dc5;
  let b = 0x1000193;
  for (let i = 0; i < uri.length; i++) {
    const c = uri.charCodeAt(i);
    a = Math.imul(a ^ c, 0x01000193);
    b = Math.imul(b ^ c, 0x5bd1e995);
  }
  return (a >>> 0) * 0x100000 + ((b >>> 0) & 0xfffff);
}

/** The DJ puts things in the queue that are not tracks, often nameless. */
const isBetweenTracks = (item: SpotifyItem) =>
  item.uri.startsWith("spotify:media:");

export const spotifyTitle = (item: SpotifyItem): string =>
  item.name ||
  (isBetweenTracks(item) ? "Between tracks" : "Title not given by Spotify");

export const spotifyArtists = (item: SpotifyItem): string =>
  isBetweenTracks(item)
    ? "Spotify"
    : item.artists
        .map((a) => a.name)
        .filter(Boolean)
        .join(", ");

/** Artists and albums get id 0: they have no page in dsone, and links are only
 *  drawn for a non-zero id. */
export function spotifyTrack(item: SpotifyItem): Track {
  const artists = isBetweenTracks(item)
    ? [{ id: 0, name: "Spotify" }]
    : item.artists.map((a) => ({ id: 0, name: a.name }));
  return {
    id: localId(item.uri),
    uri: item.uri,
    provider: "spotify",
    title: spotifyTitle(item),
    artist: artists[0],
    artists,
    album: item.album
      ? { id: 0, title: item.album.name, cover: item.cover ?? undefined }
      : undefined,
    duration: item.durationMs / 1000,
    explicit: item.explicit,
  };
}

/** What Soloist reports about the source: dsone itself gets decoded samples. */
export function spotifyStreamInfo(playback: SpotifyPlayback): StreamInfo {
  const source = spotifyQuality(
    playback.quality.tier,
    playback.quality.bitDepth,
  );
  const lossless = source.lossy === false;
  return {
    url: "",
    source,
    bitDepth: (lossless && playback.quality.bitDepth) || undefined,
    sampleRate: 44_100,
    codec: lossless ? "FLAC" : undefined,
    audioQuality: lossless ? "LOSSLESS" : undefined,
  };
}

export const spotifyShareUrl = (uri: string | undefined): string => {
  const [, kind, id] = (uri ?? "").split(":");
  return kind && id ? `https://open.spotify.com/${kind}/${id}` : "";
};

/** The current track of the service that owns dsone's queue: what is saved,
 *  and what goes to the history. Never a Spotify track. */
export const ownCurrentTrack = (store: Store): Track | null => {
  const current = store.get(currentTrackAtom);
  return isSpotify(current) ? store.get(parkedTrackAtom) : current;
};

/** Puts the parked track back. Its queue and history never moved. */
export function leaveSpotify(store: Store): void {
  if (!isSpotify(store.get(currentTrackAtom))) return;
  store.set(isPlayingAtom, false);
  store.set(streamInfoAtom, null);
  store.set(currentTrackAtom, store.get(parkedTrackAtom));
  store.set(parkedTrackAtom, null);
}

const samePosition = (a: SpotifyPlayback, b: SpotifyPlayback) =>
  a.position.positionMs === b.position.positionMs &&
  a.position.timestampMs === b.position.timestampMs &&
  a.position.speed === b.position.speed;

/** Applies a report of the Spotify engine to the player. */
export function applySpotifyState(store: Store, next: SpotifyState): void {
  const prev = store.get(spotifyStateAtom);
  store.set(spotifyStateAtom, next);
  const { playback } = next;

  if (!next.active) {
    leaveSpotify(store);
    return;
  }

  // Only the moment Spotify takes the engine changes who owns the player.
  // Later reports must not: the user may have just started a TIDAL or Deezer
  // track, and the engine needs a moment to let go.
  const entering = !prev.active;
  if (entering && !isSpotify(store.get(currentTrackAtom)) && playback.item) {
    if (store.get(currentVideoAtom)) {
      store.set(videoPlayingAtom, false);
      store.set(videoStreamAtom, null);
      store.set(currentVideoAtom, null);
      store.set(videoExpandedAtom, false);
    }
    store.set(parkedTrackAtom, store.get(currentTrackAtom));
    store.set(currentTrackAtom, spotifyTrack(playback.item));
  }
  const current = store.get(currentTrackAtom);
  if (!isSpotify(current)) return;

  const changed = !!playback.item && playback.item.uri !== current?.uri;
  // The name may come after the track itself.
  const described =
    !changed &&
    JSON.stringify(playback.item) !== JSON.stringify(prev.playback.item);
  if ((changed || described) && playback.item) {
    store.set(currentTrackAtom, spotifyTrack(playback.item));
  }

  const info = spotifyStreamInfo(playback);
  const shown = store.get(streamInfoAtom);
  if (entering || shown?.source?.text !== info.source?.text) {
    store.set(streamInfoAtom, info);
  }

  const playing =
    playback.status === "playing" || playback.status === "buffering";
  if (store.get(isPlayingAtom) !== playing) store.set(isPlayingAtom, playing);
  store.set(userPausedAtom, !playing);

  if (entering || changed || !samePosition(prev.playback, playback)) {
    const { positionMs, timestampMs, speed } = playback.position;
    const since = Math.max(0, Date.now() - timestampMs) * Math.max(0, speed);
    const end = playback.item?.durationMs || Infinity;
    notifySeek(Math.min(positionMs + (timestampMs ? since : 0), end) / 1000);
  }
}

/** The quality really playing, and whether it reached dsone untouched. */
export function qualityLabel(state: SpotifyState): string {
  const { tier, bitDepth } = state.playback.quality;
  const parts = [spotifyQuality(tier, bitDepth).text];
  if (tier === "lossless" && state.active && state.exact !== null) {
    parts.push(
      state.exact ? "received bit for bit" : "changed before it reached dsone",
    );
  }
  if (state.lostFrames > 0) parts.push(`${state.lostFrames} samples lost`);
  return parts.join(" · ");
}
