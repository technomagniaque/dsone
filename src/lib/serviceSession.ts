import { invoke } from "@tauri-apps/api/core";
import type { createStore } from "jotai";
import { currentViewAtom } from "../atoms/navigation";
import {
  QUEUED_SERVICES,
  currentTrackAtom,
  isPlayingAtom,
  playerServiceAtom,
  streamInfoAtom,
  userPausedAtom,
} from "../atoms/playback";
import { lastViewsAtom } from "../atoms/service";
import { parkedTrackAtom } from "../atoms/spotify";
import type { Provider } from "../types";
import { providerOf } from "./provider";
import { saveSearchHistory } from "./searchHistory";
import { bringQueue, emptyQueue, isWaiting } from "./serviceQueue";
import { viewService } from "./serviceViews";

type Store = ReturnType<typeof createStore>;

/** Removes one service from the player, before it is signed out: its track if
 *  it is what plays, and its queue. What another service plays, or has queued,
 *  is left as it is; its queue takes the player if that one is now empty. */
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

  if (service !== "spotify") {
    const other = QUEUED_SERVICES.find((s) => s !== service)!;
    if (store.get(playerServiceAtom) === service && isWaiting(store, other))
      bringQueue(store, other);
    emptyQueue(store, service);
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
  store.set(lastViewsAtom, (views) => ({ ...views, [service]: undefined }));
  if (viewService(store.get(currentViewAtom)) === service)
    store.set(currentViewAtom, { type: "home" });
}
