import { useMemo } from "react";
import { useAtom, useAtomValue } from "jotai";
import { deezerPlaylistPlayedAtAtom } from "../atoms/deezer";
import { deezerPlaylistSortAtom } from "../atoms/favorites";
import { sortDeezerPlaylists } from "../lib/deezerPlaylistSort";
import type { Playlist } from "../types";

/** The user's Deezer playlists in the order they chose (null while loading). */
export function useDeezerPlaylistSort(loaded: Playlist[] | null) {
  const [sort, setSort] = useAtom(deezerPlaylistSortAtom);
  const playedAt = useAtomValue(deezerPlaylistPlayedAtAtom);
  const playlists = useMemo(
    () => loaded && sortDeezerPlaylists(loaded, sort, playedAt),
    [loaded, sort, playedAt],
  );
  return { playlists, sort, setSort };
}
