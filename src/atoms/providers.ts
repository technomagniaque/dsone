import { atom } from "jotai";
import type { Provider } from "../types";
import { spotifySetRepeat } from "../api/spotify";
import { isSpotify, matchProvider } from "../lib/provider";
import { deezerFavoriteTrackIdsAtom } from "./deezer";
import { favoriteTrackIdsAtom } from "./favorites";
import { currentTrackAtom, repeatAtom, shuffleAtom } from "./playback";
import { spotifyStateAtom } from "./spotify";

/** Spotify's favourites are not read yet: nothing is marked as loved. */
const spotifyFavoriteTrackIdsAtom = atom<Set<number>>(new Set<number>());

/** Loved tracks of the service `item` comes from. One set per service: their
 *  ids overlap. */
export const favoriteTrackIdsAtomFor = (
  item: { provider?: Provider } | null | undefined,
) =>
  matchProvider(item, {
    tidal: () => favoriteTrackIdsAtom,
    deezer: () => deezerFavoriteTrackIdsAtom,
    spotify: () => spotifyFavoriteTrackIdsAtom,
  });

const REPEAT_MODES = ["off", "context", "track"];

/** Shuffle and repeat as shown by the player: those of Spotify while it plays,
 *  dsone's own otherwise. Neither changes the other. */
export const shownShuffleAtom = atom((get) =>
  isSpotify(get(currentTrackAtom))
    ? get(spotifyStateAtom).playback.shuffle
    : get(shuffleAtom),
);

export const shownRepeatAtom = atom(
  (get) =>
    isSpotify(get(currentTrackAtom))
      ? Math.max(0, REPEAT_MODES.indexOf(get(spotifyStateAtom).playback.repeat))
      : get(repeatAtom),
  (get, set, mode: number) => {
    if (isSpotify(get(currentTrackAtom))) {
      // Shown once Soloist confirms it.
      spotifySetRepeat(mode).catch((err) =>
        console.error("Failed to change Spotify repeat:", err),
      );
    } else {
      set(repeatAtom, mode);
    }
  },
);
