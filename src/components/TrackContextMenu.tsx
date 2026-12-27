import {
  Ban,
  ChevronRight,
  ListEnd,
  ListPlus,
  Heart,
  Radio,
  Trash2,
  ListMusic,
  Link,
} from "lucide-react";
import { useState, useRef, useCallback } from "react";
import { useSetAtom } from "jotai";
import { useToast } from "../contexts/ToastContext";
import { usePlaybackActions } from "../hooks/usePlaybackActions";
import { usePlaySource } from "../hooks/usePlaySource";
import { useFavorites } from "../hooks/useFavorites";
import { useNavigation } from "../hooks/useNavigation";
import { usePlaylists } from "../hooks/usePlaylists";
import { useContextMenu } from "../hooks/useContextMenu";
import { getTidalImageUrl, getTrackDisplayTitle, type Track } from "../types";
import { getTrackShareUrl, getVideoShareUrl } from "../utils/itemHelpers";
import { isTrackUnavailable } from "../lib/trackAvailability";
import { isContentBlocked } from "../lib/contentFilter";
import { useContentPrefs } from "../hooks/useContentPrefs";
import AddToPlaylistMenu from "./AddToPlaylistMenu";
import MenuPortal from "./MenuPortal";
import { getTrack } from "../api/tidal";
import {
  deezerDislikeTrack,
  deezerRemoveTracksFromPlaylist,
} from "../api/deezer";
import { deezerPlaylistsVersionAtom } from "../atoms/deezer";
import { spotifyShareUrl } from "../lib/spotifySession";
import {
  isDeezer,
  isSpotify,
  isTidal,
  matchProvider,
  providerOf,
} from "../lib/provider";
import {
  deezerTrackMixPlayable,
  getDeezerShareUrl,
} from "../lib/deezerSources";

interface TrackContextMenuProps {
  track: Track;
  index: number;
  anchorRef: React.RefObject<HTMLButtonElement | null>;
  /** When provided (right-click), the menu opens at the cursor position */
  cursorPosition?: { x: number; y: number };
  onClose: () => void;
  /** If set, shows "Remove from playlist" option */
  playlistId?: string;
  isUserPlaylist?: boolean;
  onTrackRemoved?: (index: number) => void;
}

export default function TrackContextMenu({
  track,
  index,
  anchorRef,
  cursorPosition,
  onClose,
  playlistId,
  isUserPlaylist,
  onTrackRemoved,
}: TrackContextMenuProps) {
  const { addToQueue, playNextInQueue } = usePlaybackActions();
  const playSource = usePlaySource();
  const { isTrackFavorite, addFavoriteTrack, removeFavoriteTrack } =
    useFavorites();
  const deezer = isDeezer(track);
  // dsone's queue, favourites and playlists do not hold Spotify tracks.
  const spotify = isSpotify(track);
  const { navigateToMix } = useNavigation();
  const { removeTrackFromPlaylist } = usePlaylists();
  const bumpDeezerPlaylists = useSetAtom(deezerPlaylistsVersionAtom);
  const { showToast } = useToast();

  const [showPlaylistSubmenu, setShowPlaylistSubmenu] = useState(false);
  const [radioLoading, setRadioLoading] = useState(false);

  // Fake anchor ref for AddToPlaylistMenu positioning — we'll use the menu itself
  const playlistBtnRef = useRef<HTMLButtonElement | null>(null);

  const isFav = isTrackFavorite(track);
  const canRemoveFromPlaylist = !!playlistId && !!isUserPlaylist;
  const contentPrefs = useContentPrefs();
  const unavailable =
    isTrackUnavailable(track) || isContentBlocked(track, contentPrefs);

  const { menuRef, style } = useContextMenu({
    cursorPosition,
    anchorRef,
    suppressClose: showPlaylistSubmenu,
    onClose,
  });

  const trackTitle = getTrackDisplayTitle(track) || (track as any).name || "";
  const trackLabel =
    trackTitle.length > 30 ? trackTitle.slice(0, 28) + "…" : trackTitle;

  const trackSource = track.album
    ? {
        type: matchProvider(track, {
          tidal: () => "album",
          deezer: () => "deezer-album",
          spotify: () => "spotify-album",
        }),
        id: track.album.id,
        name: track.album.title,
        image: track.album.cover,
      }
    : undefined;

  const handlePlayNext = useCallback(() => {
    playNextInQueue(track, trackSource);
    showToast(`"${trackLabel}" will play next`);
    onClose();
  }, [track, trackLabel, trackSource, playNextInQueue, showToast, onClose]);

  const handleAddToQueue = useCallback(() => {
    addToQueue(track, trackSource);
    showToast(`Added "${trackLabel}" to queue`);
    onClose();
  }, [track, trackLabel, trackSource, addToQueue, showToast, onClose]);

  const handleToggleFavorite = useCallback(async () => {
    try {
      if (isFav) {
        await removeFavoriteTrack(track.id, track);
        showToast(`Removed "${trackLabel}" from Loved tracks`);
      } else {
        await addFavoriteTrack(track.id, track);
        showToast(`Added "${trackLabel}" to Loved tracks`);
      }
    } catch (err) {
      console.error("Failed to toggle favorite:", err);
      showToast("Failed to update Loved tracks", "error");
    }
    onClose();
  }, [
    track,
    trackLabel,
    isFav,
    addFavoriteTrack,
    removeFavoriteTrack,
    showToast,
    onClose,
  ]);

  const handleDislike = useCallback(async () => {
    try {
      await deezerDislikeTrack(track.id);
      showToast(`Excluded "${trackLabel}" from Deezer recommendations`);
    } catch (err) {
      console.error("Failed to dislike Deezer track:", err);
      showToast("Failed to update Deezer recommendations", "error");
    }
    onClose();
  }, [track.id, trackLabel, showToast, onClose]);

  const handleGoToTrackRadio = useCallback(async () => {
    if (radioLoading) return; // guard against double-click during fetch
    if (deezer) {
      setRadioLoading(true);
      try {
        const src = await deezerTrackMixPlayable(track);
        await playSource(src);
        showToast(`Playing "${trackLabel}" Radio`);
      } catch {
        showToast("Track radio unavailable", "info");
      } finally {
        setRadioLoading(false);
        onClose();
      }
      return;
    }
    let mixId = track.mixes?.TRACK_MIX;
    if (!mixId) {
      // Tracks loaded into playback often lack `mixes`; the track-detail
      // endpoint (/tracks/{id}) carries it.
      setRadioLoading(true);
      try {
        const detail = await getTrack(track.id);
        mixId = detail.mixes?.TRACK_MIX;
      } catch {
        /* fall through to the unavailable toast */
      } finally {
        setRadioLoading(false);
      }
    }
    if (!mixId) {
      showToast("Track radio unavailable", "info");
      onClose();
      return;
    }
    navigateToMix(mixId, {
      title: `${track.title} Radio`,
      image: track.album?.cover
        ? getTidalImageUrl(track.album.cover, 640)
        : undefined,
      subtitle: `Based on ${track.artist?.name ?? ""}`,
      mixType: "TRACK_MIX",
      artistId: track.artist?.id,
      artistName: track.artist?.name,
      artistPicture: track.artist?.picture,
    });
    onClose();
  }, [
    radioLoading,
    deezer,
    track,
    trackLabel,
    playSource,
    navigateToMix,
    showToast,
    onClose,
  ]);

  const handleRemoveFromPlaylist = useCallback(async () => {
    if (!playlistId) return;
    try {
      await matchProvider<Promise<void>>(track, {
        tidal: () => removeTrackFromPlaylist(playlistId, index),
        deezer: async () => {
          await deezerRemoveTracksFromPlaylist(Number(playlistId), [track.id]);
          bumpDeezerPlaylists((v) => v + 1);
        },
        spotify: () =>
          Promise.reject(new Error("Spotify playlists are changed in its app")),
      });
      onTrackRemoved?.(index);
      showToast(`Removed "${trackLabel}" from playlist`);
    } catch (err) {
      console.error("Failed to remove track from playlist:", err);
      showToast("Failed to remove track", "error");
    }
    onClose();
  }, [
    playlistId,
    track,
    index,
    trackLabel,
    removeTrackFromPlaylist,
    bumpDeezerPlaylists,
    onTrackRemoved,
    showToast,
    onClose,
  ]);

  const handleShare = useCallback(async () => {
    try {
      const url = matchProvider(track, {
        tidal: () =>
          track.itemType === "video"
            ? getVideoShareUrl(track.id)
            : getTrackShareUrl(track.id),
        deezer: () => getDeezerShareUrl("track", track.id),
        spotify: () => spotifyShareUrl(track.uri),
      });
      await navigator.clipboard.writeText(url);
      showToast("Copied share link to clipboard");
    } catch {
      showToast("Failed to copy link", "error");
    }
    onClose();
  }, [track, showToast, onClose]);

  const menuItemClass =
    "w-full flex items-center gap-3 px-4 py-2.5 hover:bg-th-hl-faint transition-colors text-left text-[14px] text-th-text-secondary hover:text-th-text-primary";

  return (
    <MenuPortal>
      <div
        ref={menuRef}
        className="z-[9999] w-[240px] bg-th-surface rounded-xl border border-th-border-popover shadow-2xl shadow-black/60 overflow-hidden flex flex-col py-1"
        style={style}
        onClick={(e) => e.stopPropagation()}
      >
        {!spotify && (
          <>
            {/* Play next — disabled when track is unavailable */}
            <button
              className={`${menuItemClass} ${unavailable ? "opacity-40 cursor-default pointer-events-none" : ""}`}
              onClick={handlePlayNext}
              disabled={unavailable}
            >
              <ListEnd size={18} className="shrink-0 text-th-text-muted" />
              <span>Play next</span>
            </button>

            {/* Add to queue — disabled when track is unavailable */}
            <button
              className={`${menuItemClass} ${unavailable ? "opacity-40 cursor-default pointer-events-none" : ""}`}
              onClick={handleAddToQueue}
              disabled={unavailable}
            >
              <ListPlus size={18} className="shrink-0 text-th-text-muted" />
              <span>Add to play queue</span>
            </button>

            {/* Divider */}
            <div className="my-1 border-t border-th-inset" />

            {/* Add to playlist (each service's playlists take its own tracks) */}
            <button
              ref={playlistBtnRef}
              className={`${menuItemClass} ${showPlaylistSubmenu ? "bg-th-hl-faint" : ""}`}
              onClick={() => setShowPlaylistSubmenu(true)}
            >
              <ListMusic size={18} className="shrink-0 text-th-text-muted" />
              <span>Add to playlist</span>
              <ChevronRight
                size={16}
                className="ml-auto shrink-0 text-th-text-muted"
              />
            </button>

            {/* Add to / Remove from Loved tracks */}
            <button className={menuItemClass} onClick={handleToggleFavorite}>
              <Heart
                size={18}
                className={`shrink-0 ${isFav ? "text-th-accent" : "text-th-text-muted"}`}
                fill={isFav ? "currentColor" : "none"}
              />
              <span>
                {isFav ? "Remove from Loved tracks" : "Add to Loved tracks"}
              </span>
            </button>
          </>
        )}

        {/* Deezer algorithm negative feedback ("Don't recommend this track") */}
        {deezer && (
          <button className={menuItemClass} onClick={handleDislike}>
            <Ban size={18} className="shrink-0 text-th-text-muted" />
            <span>Don&apos;t recommend</span>
          </button>
        )}

        {/* Go to / Start track radio (not for videos; hidden on TIDAL if mixes is populated but TRACK_MIX is absent) */}
        {track.itemType !== "video" &&
          (deezer ||
            (isTidal(track) && (!track.mixes || !!track.mixes?.TRACK_MIX))) && (
            <>
              <div className="my-1 border-t border-th-inset" />
              <button
                className={`${menuItemClass} ${radioLoading ? "opacity-60 pointer-events-none" : ""}`}
                onClick={handleGoToTrackRadio}
                disabled={radioLoading}
              >
                <Radio size={18} className="shrink-0 text-th-text-muted" />
                <span>
                  {radioLoading
                    ? "Loading radio…"
                    : deezer
                      ? "Start track radio"
                      : "Go to track radio"}
                </span>
              </button>
            </>
          )}

        {/* Share */}
        {!spotify && <div className="my-1 border-t border-th-inset" />}
        <button className={menuItemClass} onClick={handleShare}>
          <Link size={18} className="shrink-0 text-th-text-muted" />
          <span>Share</span>
        </button>

        {/* Remove from playlist (only for user's own playlist) */}
        {canRemoveFromPlaylist && (
          <>
            <div className="my-1 border-t border-th-inset" />
            <button
              className="w-full flex items-center gap-3 px-4 py-2.5 hover:bg-th-hl-faint transition-colors text-left text-[14px] text-th-error hover:text-th-error"
              onClick={handleRemoveFromPlaylist}
            >
              <Trash2 size={18} className="shrink-0" />
              <span>Remove from playlist</span>
            </button>
          </>
        )}
      </div>

      {/* Add to playlist submenu */}
      {showPlaylistSubmenu && (
        <AddToPlaylistMenu
          trackIds={[track.id]}
          provider={providerOf(track)}
          anchorRef={playlistBtnRef}
          placement="side"
          onClose={() => {
            setShowPlaylistSubmenu(false);
            onClose();
          }}
        />
      )}
    </MenuPortal>
  );
}
