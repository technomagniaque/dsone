import { useCallback } from "react";
import { useAtom, useAtomValue, useSetAtom, useStore } from "jotai";
import { invoke } from "@tauri-apps/api/core";
import {
  isAuthenticatedAtom,
  authTokensAtom,
  userNameAtom,
  currentUserAvatarAtom,
} from "../atoms/auth";
import {
  userPlaylistsAtom,
  allPlaylistsAtom,
  allFoldersAtom,
  allFoldersFetchedAtom,
  deletedPlaylistIdsAtom,
  deletedFolderIdsAtom,
  movedPlaylistsAtom,
  folderCountAdjustmentsAtom,
  addedToFolderAtom,
  renamedFoldersAtom,
  updatedPlaylistsAtom,
} from "../atoms/playlists";
import {
  favoriteTrackIdsAtom,
  favoriteVideoIdsAtom,
  favoriteAlbumIdsAtom,
  favoritePlaylistUuidsAtom,
  followedArtistIdsAtom,
  favoriteMixIdsAtom,
  optimisticFavoriteAlbumsAtom,
  optimisticFollowedArtistsAtom,
  optimisticFavoriteMixesAtom,
} from "../atoms/favorites";
import {
  forgetServicePlayback,
  forgetServiceTraces,
} from "../lib/serviceSession";
import { clearAllOffsets } from "../lib/scrollMemory";
import {
  clearCache,
  getPlaylistFolders,
  normalizePlaylistFolders,
} from "../api/tidal";
import type {
  AuthTokens,
  PkceAuthParams,
  DeviceAuthResponse,
  Playlist,
  PlaylistOrFolder,
} from "../types";

export function useAuth() {
  const store = useStore();
  const [isAuthenticated, setIsAuthenticated] = useAtom(isAuthenticatedAtom);
  const [authTokens, setAuthTokens] = useAtom(authTokensAtom);
  const userName = useAtomValue(userNameAtom);

  // Cross-domain setters for logout
  const setUserName = useSetAtom(userNameAtom);
  const setCurrentUserAvatar = useSetAtom(currentUserAvatarAtom);
  const setUserPlaylists = useSetAtom(userPlaylistsAtom);
  const setFavoriteTrackIds = useSetAtom(favoriteTrackIdsAtom);
  const setFavoriteVideoIds = useSetAtom(favoriteVideoIdsAtom);
  const setFavoriteAlbumIds = useSetAtom(favoriteAlbumIdsAtom);
  const setFavoritePlaylistUuids = useSetAtom(favoritePlaylistUuidsAtom);
  const setFollowedArtistIds = useSetAtom(followedArtistIdsAtom);
  const setFavoriteMixIds = useSetAtom(favoriteMixIdsAtom);
  const setOptimisticFavoriteAlbums = useSetAtom(optimisticFavoriteAlbumsAtom);
  const setOptimisticFollowedArtists = useSetAtom(
    optimisticFollowedArtistsAtom,
  );
  const setOptimisticFavoriteMixes = useSetAtom(optimisticFavoriteMixesAtom);
  const setAllPlaylists = useSetAtom(allPlaylistsAtom);
  const setAllFolders = useSetAtom(allFoldersAtom);
  const setAllFoldersFetched = useSetAtom(allFoldersFetchedAtom);
  const setDeletedPlaylistIds = useSetAtom(deletedPlaylistIdsAtom);
  const setDeletedFolderIds = useSetAtom(deletedFolderIdsAtom);
  const setMovedPlaylists = useSetAtom(movedPlaylistsAtom);
  const setFolderCountAdjustments = useSetAtom(folderCountAdjustmentsAtom);
  const setAddedToFolder = useSetAtom(addedToFolderAtom);
  const setRenamedFolders = useSetAtom(renamedFoldersAtom);
  const setUpdatedPlaylists = useSetAtom(updatedPlaylistsAtom);

  // NOTE: Auth loading effect has been moved to AppInitializer
  // to avoid running once per component that calls useAuth().

  const importSession = useCallback(
    async (
      clientId: string,
      clientSecret: string,
      refreshToken: string,
      accessToken?: string,
    ): Promise<AuthTokens> => {
      try {
        const tokens = await invoke<AuthTokens>("import_session", {
          clientId,
          clientSecret,
          refreshToken,
          accessToken: accessToken || null,
        });
        let userId = tokens.user_id;
        if (!userId) {
          try {
            userId = await invoke<number>("get_session_user_id");
          } catch (e) {
            console.error("Failed to get user ID:", e);
          }
        }
        const updatedTokens = { ...tokens, user_id: userId };
        setAuthTokens(updatedTokens);
        setIsAuthenticated(true);
        return updatedTokens;
      } catch (error) {
        console.error("Failed to import session:", error);
        throw error;
      }
    },
    [setAuthTokens, setIsAuthenticated],
  );

  const startDeviceAuth = useCallback(
    async (
      clientId: string,
      clientSecret: string,
    ): Promise<DeviceAuthResponse> => {
      try {
        return await invoke<DeviceAuthResponse>("start_device_auth", {
          clientId,
          clientSecret,
        });
      } catch (error) {
        console.error("Failed to start device auth:", error);
        throw error;
      }
    },
    [],
  );

  const pollDeviceAuth = useCallback(
    async (
      deviceCode: string,
      clientId: string,
      clientSecret: string,
    ): Promise<AuthTokens | null> => {
      try {
        const result = await invoke<AuthTokens | null>("poll_device_auth", {
          deviceCode,
          clientId,
          clientSecret,
        });

        if (result) {
          let userId = result.user_id;
          if (!userId) {
            try {
              userId = await invoke<number>("get_session_user_id");
            } catch (e) {
              console.error("Failed to get user ID:", e);
            }
          }
          const updatedTokens = { ...result, user_id: userId };
          setAuthTokens(updatedTokens);
          setIsAuthenticated(true);
          return updatedTokens;
        }

        return null;
      } catch (error) {
        console.error("Failed to poll device auth:", error);
        throw error;
      }
    },
    [setAuthTokens, setIsAuthenticated],
  );

  const startPkceAuth = useCallback(
    async (clientId: string): Promise<PkceAuthParams> => {
      try {
        return await invoke<PkceAuthParams>("start_pkce_auth", { clientId });
      } catch (error) {
        console.error("Failed to start PKCE auth:", error);
        throw error;
      }
    },
    [],
  );

  const completePkceAuth = useCallback(
    async (
      code: string,
      codeVerifier: string,
      clientUniqueKey: string,
      clientId: string,
      clientSecret: string,
    ): Promise<AuthTokens> => {
      try {
        const tokens = await invoke<AuthTokens>("complete_pkce_auth", {
          code,
          codeVerifier,
          clientUniqueKey,
          clientId,
          clientSecret,
        });

        let userId = tokens.user_id;
        if (!userId) {
          try {
            userId = await invoke<number>("get_session_user_id");
          } catch (e) {
            console.error("Failed to get user ID:", e);
          }
        }

        const updatedTokens = { ...tokens, user_id: userId };
        setAuthTokens(updatedTokens);
        setIsAuthenticated(true);
        return updatedTokens;
      } catch (error) {
        console.error("Failed to complete PKCE auth:", error);
        throw error;
      }
    },
    [setAuthTokens, setIsAuthenticated],
  );

  const logout = useCallback(async () => {
    await forgetServicePlayback(store, "tidal");
    try {
      await invoke("logout");
    } catch (error) {
      console.error("Failed to logout:", error);
    } finally {
      clearCache();
      setAuthTokens(null);
      setIsAuthenticated(false);
      setUserName("TIDAL User");
      setCurrentUserAvatar(null);
      // Favorites (all kinds) + optimistic overlays
      setFavoriteTrackIds(new Set());
      setFavoriteVideoIds(new Set());
      setFavoriteAlbumIds(new Set());
      setFavoritePlaylistUuids(new Set());
      setFollowedArtistIds(new Set());
      setFavoriteMixIds(new Set());
      setOptimisticFavoriteAlbums([]);
      setOptimisticFollowedArtists([]);
      setOptimisticFavoriteMixes([]);
      // Playlists / folders (lists + optimistic mutation overlays)
      setUserPlaylists([]);
      setAllPlaylists([]);
      setAllFolders([]);
      setAllFoldersFetched(false);
      setDeletedPlaylistIds(new Set());
      setDeletedFolderIds(new Set());
      setMovedPlaylists(new Map());
      setFolderCountAdjustments(new Map());
      setAddedToFolder(new Map());
      setRenamedFolders(new Map());
      setUpdatedPlaylists(new Map());
      // Navigation
      clearAllOffsets();
      forgetServiceTraces(store, "tidal");
    }
  }, [
    store,
    setAuthTokens,
    setIsAuthenticated,
    setUserName,
    setCurrentUserAvatar,
    setUserPlaylists,
    setFavoriteTrackIds,
    setFavoriteVideoIds,
    setFavoriteAlbumIds,
    setFavoritePlaylistUuids,
    setFollowedArtistIds,
    setFavoriteMixIds,
    setOptimisticFavoriteAlbums,
    setOptimisticFollowedArtists,
    setOptimisticFavoriteMixes,
    setAllPlaylists,
    setAllFolders,
    setAllFoldersFetched,
    setDeletedPlaylistIds,
    setDeletedFolderIds,
    setMovedPlaylists,
    setFolderCountAdjustments,
    setAddedToFolder,
    setRenamedFolders,
    setUpdatedPlaylists,
  ]);

  const getUserPlaylists = useCallback(
    async (_userId: number): Promise<Playlist[]> => {
      try {
        const result = await getPlaylistFolders("root", 0, 50);
        const normalized = normalizePlaylistFolders(result);
        const playlists = normalized.items
          .filter(
            (i): i is Extract<PlaylistOrFolder, { kind: "playlist" }> =>
              i.kind === "playlist",
          )
          .map((i) => i.data);
        setUserPlaylists(playlists);
        return playlists;
      } catch (error) {
        console.error("Failed to get playlists:", error);
        return [];
      }
    },
    [setUserPlaylists],
  );

  return {
    isAuthenticated,
    authTokens,
    userName,
    importSession,
    startDeviceAuth,
    pollDeviceAuth,
    startPkceAuth,
    completePkceAuth,
    logout,
    getUserPlaylists,
  };
}
