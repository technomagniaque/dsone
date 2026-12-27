import { useCallback } from "react";
import { useAtomValue, useStore } from "jotai";
import {
  deezerFavoriteAlbumIdsAtom,
  deezerFavoriteArtistIdsAtom,
  deezerFavoritePlaylistIdsAtom,
  deezerFavoriteTrackIdsAtom,
  deezerUserAtom,
  type DeezerUser,
} from "../atoms/deezer";
import {
  deezerGetFavoriteTracks,
  deezerGetUserAlbums,
  deezerGetUserArtists,
  deezerGetUserPlaylists,
  deezerLogin,
  deezerLogout,
} from "../api/deezer";
import {
  forgetServicePlayback,
  forgetServiceTraces,
} from "../lib/serviceSession";

/** Fill the Deezer favourite-id sets (non-blocking, errors only logged). */
export function loadDeezerFavoriteIds(store: ReturnType<typeof useStore>) {
  deezerGetFavoriteTracks()
    .then((tracks) =>
      store.set(deezerFavoriteTrackIdsAtom, new Set(tracks.map((t) => t.id))),
    )
    .catch((err) => console.error("Failed to load Deezer favorites:", err));
  deezerGetUserAlbums()
    .then((albums) =>
      store.set(deezerFavoriteAlbumIdsAtom, new Set(albums.map((a) => a.id))),
    )
    .catch((err) =>
      console.error("Failed to load Deezer favorite albums:", err),
    );
  deezerGetUserArtists()
    .then((artists) =>
      store.set(deezerFavoriteArtistIdsAtom, new Set(artists.map((a) => a.id))),
    )
    .catch((err) =>
      console.error("Failed to load Deezer favorite artists:", err),
    );
  deezerGetUserPlaylists()
    .then((playlists) =>
      store.set(
        deezerFavoritePlaylistIdsAtom,
        new Set(playlists.map((p) => p.uuid)),
      ),
    )
    .catch((err) =>
      console.error("Failed to load Deezer favorite playlists:", err),
    );
}

export function useDeezer() {
  const store = useStore();
  const user = useAtomValue(deezerUserAtom);

  const login = useCallback(
    async (arl: string): Promise<DeezerUser> => {
      const u = await deezerLogin(arl.trim());
      store.set(deezerUserAtom, u);
      loadDeezerFavoriteIds(store);
      return u;
    },
    [store],
  );

  const logout = useCallback(async () => {
    // Drop Deezer audio first so nothing keeps streaming through a session
    // the backend is about to forget.
    await forgetServicePlayback(store, "deezer");
    try {
      await deezerLogout();
    } catch (err) {
      console.error("Failed to log out of Deezer:", err);
    } finally {
      store.set(deezerUserAtom, null);
      store.set(deezerFavoriteTrackIdsAtom, new Set<number>());
      store.set(deezerFavoriteAlbumIdsAtom, new Set<number>());
      store.set(deezerFavoriteArtistIdsAtom, new Set<number>());
      store.set(deezerFavoritePlaylistIdsAtom, new Set<string>());
      forgetServiceTraces(store, "deezer");
    }
  }, [store]);

  return { user, login, logout };
}
