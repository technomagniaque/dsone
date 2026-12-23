import type { Provider } from "../types";
import { matchProvider } from "../lib/provider";
import { deezerFavoriteTrackIdsAtom } from "./deezer";
import { favoriteTrackIdsAtom } from "./favorites";

/** Loved tracks of the service `item` comes from. One set per service: their
 *  ids overlap. */
export const favoriteTrackIdsAtomFor = (
  item: { provider?: Provider } | null | undefined,
) =>
  matchProvider(item, {
    tidal: () => favoriteTrackIdsAtom,
    deezer: () => deezerFavoriteTrackIdsAtom,
  });
