import { invoke } from "@tauri-apps/api/core";
import type { createStore } from "jotai";
import { currentViewAtom } from "../atoms/navigation";
import {
  contextSourceAtom,
  currentTrackAtom,
  historyAtom,
  isPlayingAtom,
  manualQueueAtom,
  originalQueueAtom,
  playbackSourceAtom,
  queueAtom,
  queueEpochAtom,
  streamInfoAtom,
  userPausedAtom,
} from "../atoms/playback";
import { parkedTrackAtom } from "../atoms/spotify";
import type { AppView, PlaybackSource, Provider } from "../types";
import { providerOf } from "./provider";
import { saveSearchHistory } from "./searchHistory";

type Store = ReturnType<typeof createStore>;

/** Service a page belongs to; null for the home page, which every service has. */
export function viewService(view: AppView): Provider | null {
  switch (view.type) {
    case "home":
      return null;
    case "album":
    case "playlist":
    case "artist":
    case "search":
      return providerOf(view);
    case "deezerHome":
    case "deezerFavorites":
    case "deezerFlow":
      return "deezer";
    case "spotify":
      return "spotify";
    default:
      return "tidal";
  }
}

const sourceIsOf = (source: PlaybackSource | null, service: Provider) =>
  !!source?.tracks.length &&
  source.tracks.every((t) => providerOf(t) === service);

/** Removes one service from the player, before it is signed out: its track if
 *  it is what plays, and its tracks everywhere they wait. What another service
 *  plays, or has queued, is left as it is. */
export async function forgetServicePlayback(
  store: Store,
  service: Provider,
): Promise<void> {
  const mine = (t: { provider?: Provider } | null) =>
    !!t && providerOf(t) === service;
  const playing = mine(store.get(currentTrackAtom));

  // First, so that a track event still on its way finds nothing to act on.
  if (playing) {
    store.set(isPlayingAtom, false);
    store.set(currentTrackAtom, null);
    store.set(streamInfoAtom, null);
    store.set(userPausedAtom, false);
  }
  if (mine(store.get(parkedTrackAtom))) store.set(parkedTrackAtom, null);

  // A list still loading page by page must not go on filling the queue.
  const filling = store.get(contextSourceAtom);
  if (
    filling?.tracks.length
      ? sourceIsOf(filling, service)
      : store.get(queueAtom).some(mine)
  ) {
    store.set(queueEpochAtom, store.get(queueEpochAtom) + 1);
  }
  for (const tracks of [queueAtom, manualQueueAtom, historyAtom]) {
    if (store.get(tracks).some(mine))
      store.set(
        tracks,
        store.get(tracks).filter((t) => !mine(t)),
      );
  }
  const original = store.get(originalQueueAtom);
  if (original?.some(mine)) {
    const left = original.filter((t) => !mine(t));
    store.set(originalQueueAtom, left.length > 0 ? left : null);
  }
  for (const source of [playbackSourceAtom, contextSourceAtom]) {
    const value = store.get(source);
    if (sourceIsOf(value, service)) store.set(source, null);
    else if (value?.tracks.some(mine))
      store.set(source, {
        ...value,
        tracks: value.tracks.filter((t) => !mine(t)),
      });
  }

  if (playing) {
    await invoke("stop_track").catch((err) =>
      console.error("Failed to stop playback:", err),
    );
  }
}

/** What the interface remembers of a service, once it is signed out. */
export function forgetServiceTraces(store: Store, service: Provider): void {
  saveSearchHistory(service, []);
  if (viewService(store.get(currentViewAtom)) === service)
    store.set(currentViewAtom, { type: "home" });
}
