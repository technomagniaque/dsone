import { useEffect, useRef } from "react";
import { useStore } from "jotai";
import { listen } from "@tauri-apps/api/event";
import { spotifyGetState, type SpotifyState } from "../api/spotify";
import { bitPerfectAtom } from "../atoms/playback";
import { applySpotifyState } from "../lib/spotifySession";

/** Keeps the player in step with the Spotify engine. Mounted once. */
export function useSpotifySync(setVolume: (level: number) => unknown) {
  const store = useStore();
  const setVolumeRef = useRef(setVolume);
  setVolumeRef.current = setVolume;

  useEffect(() => {
    let heard = false;
    const state = listen<SpotifyState>("spotify-state", (e) => {
      heard = true;
      applySpotifyState(store, e.payload);
    });
    // What happened before the listener was attached. An event wins over it.
    void state
      .then(spotifyGetState)
      .then((s) => {
        if (!heard && s) applySpotifyState(store, s);
      })
      .catch(() => {});
    // Volume moved in the Spotify app. Bit-perfect output has no volume.
    const volume = listen<number>("spotify-volume", (e) => {
      if (!store.get(bitPerfectAtom))
        void setVolumeRef.current(e.payload / 100);
    });
    return () => {
      void state.then((off) => off());
      void volume.then((off) => off());
    };
  }, [store]);
}
