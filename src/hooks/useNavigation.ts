import { useCallback, startTransition } from "react";
import { useSetAtom, useStore } from "jotai";
import { currentViewAtom } from "../atoms/navigation";
import { currentServiceAtom } from "../atoms/service";
import { catalogQueryAtom } from "../atoms/spotifyCatalog";
import { drawerOpenAtom, maximizedPlayerAtom } from "../atoms/ui";
import { isSpotify, isTidal } from "../lib/provider";
import { pushView } from "../lib/scrollMemory";
import { homeView } from "../lib/serviceViews";
import type { AppView, ProfilePlaylist, Provider } from "../types";

// TIDAL views do not carry the field, so they keep their exact shape (history
// entries, equality checks and tests compare them structurally).
const providerField = (provider?: Provider) =>
  isTidal({ provider }) ? {} : { provider };

export function useNavigation() {
  const store = useStore();
  const setCurrentView = useSetAtom(currentViewAtom);
  const setDrawerOpen = useSetAtom(drawerOpenAtom);
  const setMaximized = useSetAtom(maximizedPlayerAtom);

  // NOTE: Popstate listener lives in AppInitializer (closes overlays there too).

  // Every navigation dismisses the player overlays (Queue View + fullscreen
  // player) so the destination page isn't left hidden behind them.
  const navigate = useCallback(
    (view: AppView) => {
      setDrawerOpen(false);
      setMaximized(false);
      const stamped = pushView(view);
      // Wrap in startTransition so React can show the new page's skeleton
      // immediately without blocking on unmounting the old page's heavy DOM.
      startTransition(() => {
        setCurrentView(stamped);
      });
    },
    [setCurrentView, setDrawerOpen, setMaximized],
  );

  const navigateToAlbum = useCallback(
    (
      albumId: number,
      albumInfo?: { title: string; cover?: string; artistName?: string },
      provider?: Provider,
    ) => {
      navigate({
        type: "album",
        albumId,
        albumInfo,
        ...providerField(provider),
      });
    },
    [navigate],
  );

  const navigateToPlaylist = useCallback(
    (
      playlistId: string,
      playlistInfo?: {
        title: string;
        image?: string;
        description?: string;
        creatorName?: string;
        numberOfTracks?: number;
        numberOfVideos?: number;
        isUserPlaylist?: boolean;
      },
      provider?: Provider,
    ) => {
      navigate({
        type: "playlist",
        playlistId,
        playlistInfo,
        ...providerField(provider),
      });
    },
    [navigate],
  );

  const navigateToFavorites = useCallback(() => {
    navigate({ type: "favorites" });
  }, [navigate]);

  const navigateHome = useCallback(() => {
    navigate(homeView(store.get(currentServiceAtom)));
  }, [navigate, store]);

  const navigateToSearch = useCallback(
    (query: string, provider?: Provider) => {
      // Spotify is searched on its own page, which also has the steps to
      // connect it; the search then runs once they are done.
      if (isSpotify({ provider })) {
        store.set(catalogQueryAtom, query);
        navigate(homeView("spotify"));
        return;
      }
      navigate({ type: "search", query, ...providerField(provider) });
    },
    [navigate, store],
  );

  const navigateToViewAll = useCallback(
    (title: string, apiPath: string, artistId?: number) => {
      navigate({ type: "viewAll", title, apiPath, artistId });
    },
    [navigate],
  );

  const navigateToArtist = useCallback(
    (
      artistId: number,
      artistInfo?: { name: string; picture?: string },
      provider?: Provider,
    ) => {
      navigate({
        type: "artist",
        artistId,
        artistInfo,
        ...providerField(provider),
      });
    },
    [navigate],
  );

  const navigateToMix = useCallback(
    (
      mixId: string,
      mixInfo?: {
        title: string;
        image?: string;
        subtitle?: string;
        mixType?: string;
        artistId?: number;
        artistName?: string;
        artistPicture?: string;
      },
    ) => {
      navigate({ type: "mix", mixId, mixInfo });
    },
    [navigate],
  );

  const navigateToArtistTracks = useCallback(
    (artistId: number, artistName: string) => {
      navigate({ type: "artistTracks", artistId, artistName });
    },
    [navigate],
  );

  const navigateToProfile = useCallback(() => {
    navigate({ type: "profile" });
  }, [navigate]);

  const navigateToProfilePlaylists = useCallback(
    (playlists: ProfilePlaylist[], profileName: string) => {
      navigate({ type: "profilePlaylists", playlists, profileName });
    },
    [navigate],
  );

  const navigateToExplore = useCallback(() => {
    navigate({ type: "explore" });
  }, [navigate]);

  const navigateToExplorePage = useCallback(
    (apiPath: string, title: string) => {
      navigate({ type: "explorePage", apiPath, title });
    },
    [navigate],
  );

  const navigateToFeed = useCallback(() => {
    navigate({ type: "feed" });
  }, [navigate]);

  const navigateToLibraryViewAll = useCallback(
    (libraryType: "playlists" | "albums" | "artists" | "mixes") => {
      navigate({ type: "libraryViewAll", libraryType });
    },
    [navigate],
  );

  const navigateToPlaylistFolder = useCallback(
    (folderId: string, folderName: string) => {
      navigate({
        type: "libraryViewAll",
        libraryType: "playlists",
        folderId,
        folderName,
      });
    },
    [navigate],
  );

  return {
    navigateTo: navigate,
    navigateToAlbum,
    navigateToPlaylist,
    navigateToFavorites,
    navigateHome,
    navigateToSearch,
    navigateToViewAll,
    navigateToArtist,
    navigateToArtistTracks,
    navigateToMix,
    navigateToProfile,
    navigateToProfilePlaylists,
    navigateToExplore,
    navigateToExplorePage,
    navigateToFeed,
    navigateToLibraryViewAll,
    navigateToPlaylistFolder,
  };
}
