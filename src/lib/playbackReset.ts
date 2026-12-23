import { invoke } from "@tauri-apps/api/core";
import type { createStore } from "jotai";
import {
  QUEUED_SERVICES,
  currentTrackAtom,
  isPlayingAtom,
} from "../atoms/playback";
import { emptyQueue } from "./serviceQueue";

type Store = ReturnType<typeof createStore>;

export function resetPlaybackForContentChange(store: Store): void {
  invoke("stop_track").catch(() => {});
  store.set(currentTrackAtom, null);
  store.set(isPlayingAtom, false);
  QUEUED_SERVICES.forEach((service) => emptyQueue(store, service));
}
