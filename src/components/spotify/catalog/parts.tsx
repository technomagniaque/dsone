import { openUrl } from "@tauri-apps/plugin-opener";
import {
  CircleCheck,
  CirclePlus,
  ExternalLink,
  Loader2,
  Music,
  Play,
} from "lucide-react";
import type { CatalogEntry, CatalogPage } from "../../../api/spotifyCatalog";
import ExplicitBadge from "../../ExplicitBadge";
import MediaCard from "../../MediaCard";
import { useCatalogActions, useMorePages, useSaved } from "./useCatalog";

export const accentButton =
  "flex items-center gap-2 px-5 py-2 rounded-full bg-th-accent text-th-on-accent text-[13px] font-semibold hover:bg-th-accent-hover disabled:opacity-40 transition-colors";
const quietButton =
  "self-start px-4 py-2 rounded-full bg-th-button text-th-text-primary text-[12.5px] hover:bg-th-button-hover disabled:opacity-40 transition-colors";

export function Loading() {
  return (
    <Loader2
      role="status"
      aria-label="Loading"
      size={22}
      className="animate-spin text-th-text-muted my-6"
    />
  );
}

export function Failure({
  message,
  onRetry,
}: {
  message: string;
  onRetry: () => void;
}) {
  return (
    <div role="alert" className="flex flex-col gap-3 my-4">
      <p className="text-[13px] text-th-error">{message}</p>
      <button className={quietButton} onClick={onRetry}>
        Try again
      </button>
    </div>
  );
}

/** Artwork as Spotify supplies it: whole, nothing drawn over it, corners of
 *  4px (8px when large). */
export function Cover({
  entry,
  className,
}: {
  entry: CatalogEntry;
  className: string;
}) {
  return entry.cover ? (
    <img
      src={entry.cover}
      alt=""
      loading="lazy"
      className={`object-contain rounded ${className}`}
    />
  ) : (
    <span
      className={`flex items-center justify-center bg-th-inset text-th-text-faint ${className}`}
    >
      <Music size={18} />
    </span>
  );
}

/** Spotify asks for a way back to it wherever its content is shown, in these
 *  words. Its logo is not here: its licence does not let us pass it on. */
export function SpotifyLink({
  entry,
  label = false,
}: {
  entry: Pick<CatalogEntry, "name"> & { link: string | null };
  label?: boolean;
}) {
  const { link } = entry;
  if (!link) return null;
  return (
    <button
      type="button"
      aria-label={`Listen on Spotify: ${entry.name}`}
      title="Listen on Spotify"
      onClick={() => void openUrl(link).catch(() => {})}
      className="flex items-center gap-1.5 text-[12.5px] text-th-text-muted hover:text-th-text-primary"
    >
      <ExternalLink size={14} />
      {label && "Listen on Spotify"}
    </button>
  );
}

/** Always a "+", never a heart: Spotify's rule. */
export function SaveButton({
  entry,
  saved,
  onToggle,
}: {
  entry: CatalogEntry;
  saved: boolean | undefined;
  onToggle: (uri: string) => void;
}) {
  if (saved === undefined) return null;
  return (
    <button
      type="button"
      aria-pressed={saved}
      aria-label={`${saved ? "Remove" : "Save"} ${entry.name} ${saved ? "from" : "to"} your Spotify library`}
      onClick={() => onToggle(entry.uri)}
      className={saved ? "text-th-accent" : "text-th-text-muted"}
    >
      {saved ? <CircleCheck size={16} /> : <CirclePlus size={16} />}
    </button>
  );
}

const duration = (ms: number) => {
  const s = Math.round(ms / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
};

/** Rows of dsone's TrackList need TIDAL or Deezer ids and feed dsone's queue;
 *  these play through Spotify and touch neither. */
function TrackRows({
  tracks,
  fromLibrary,
  within,
}: {
  tracks: CatalogEntry[];
  fromLibrary?: boolean;
  within?: string;
}) {
  const { play, open } = useCatalogActions();
  const { saved, toggle } = useSaved(tracks, fromLibrary);
  return (
    <ol className="flex flex-col gap-0.5">
      {tracks.map((t, i) => (
        <li
          key={`${t.uri}-${i}`}
          className={`flex items-center gap-3 px-2 py-1.5 rounded-md hover:bg-th-surface-hover ${t.playable ? "" : "opacity-40"}`}
        >
          {t.cover && <Cover entry={t} className="w-10 h-10 shrink-0" />}
          <span className="flex-1 min-w-0">
            <span className="flex items-center gap-1.5">
              <button
                type="button"
                disabled={!t.playable}
                aria-label={`Play ${t.name}`}
                title={t.name}
                onClick={() => play(t, within)}
                className="text-[13px] text-th-text-primary truncate hover:underline disabled:no-underline"
              >
                {t.name || "Unknown title"}
              </button>
              {t.explicit && <ExplicitBadge />}
            </span>
            <span className="block text-[12px] text-th-text-muted truncate">
              {t.artists.map((a, n) => (
                <span key={`${a.id}-${n}`}>
                  {n > 0 && ", "}
                  {a.id ? (
                    <button
                      type="button"
                      className="hover:underline"
                      onClick={() => open("artist", a.id)}
                    >
                      {a.name}
                    </button>
                  ) : (
                    a.name
                  )}
                </span>
              ))}
            </span>
          </span>
          {t.album?.id && (
            <button
              type="button"
              title={t.album.name}
              onClick={() => open("album", t.album!.id)}
              className="hidden md:block w-1/4 text-left text-[12px] text-th-text-muted truncate hover:underline"
            >
              {t.album.name}
            </button>
          )}
          <SaveButton
            entry={t}
            saved={saved[t.uri]}
            onToggle={(uri) => void toggle(uri)}
          />
          <SpotifyLink entry={t} />
          <span className="w-10 text-right text-[12px] text-th-text-muted tabular-nums">
            {duration(t.durationMs)}
          </span>
        </li>
      ))}
    </ol>
  );
}

const subtitle = (e: CatalogEntry) =>
  e.kind === "playlist"
    ? (e.owner ?? "Playlist")
    : e.kind === "artist"
      ? "Artist"
      : [e.artists.map((a) => a.name).join(", "), e.year]
          .filter(Boolean)
          .join(" · ");

function Cards({ entries }: { entries: CatalogEntry[] }) {
  const { play, open } = useCatalogActions();
  return (
    <div className="grid gap-4 grid-cols-[repeat(auto-fill,minmax(165px,1fr))]">
      {entries.map((e) => (
        <div key={e.uri} className="min-w-0">
          <MediaCard
            item={{ title: e.name }}
            titleOverride={e.name}
            subtitleOverride={subtitle(e)}
            showPlayButton={false}
            imageOverride={<Cover entry={e} className="w-full h-full" />}
            onClick={() => open(e.kind, e.id)}
          />
          <div className="flex items-center justify-between px-3 pt-2">
            <button
              type="button"
              aria-label={`Play ${e.name}`}
              disabled={!e.playable}
              onClick={() => play(e)}
              className="flex items-center gap-1.5 text-[12.5px] text-th-accent hover:underline disabled:opacity-40"
            >
              <Play size={14} fill="currentColor" />
              Play
            </button>
            <SpotifyLink entry={e} />
          </div>
        </div>
      ))}
    </div>
  );
}

/** A list of one kind, with its own "show more". */
export function EntryList({
  first,
  loadMore,
  empty,
  fromLibrary,
  within,
}: {
  first: CatalogPage;
  loadMore: (cursor: string) => Promise<CatalogPage>;
  empty: string;
  fromLibrary?: boolean;
  /** The album or playlist these tracks are the list of. */
  within?: string;
}) {
  const { page, showMore, loading, error } = useMorePages(first, loadMore);
  const items = page?.items ?? [];
  const rows = items.some((e) => e.kind === "track" || e.kind === "episode");
  return (
    <div className="flex flex-col gap-4">
      {items.length === 0 && !page?.next ? (
        <p className="text-[13px] text-th-text-muted">{empty}</p>
      ) : rows ? (
        <TrackRows tracks={items} fromLibrary={fromLibrary} within={within} />
      ) : (
        <Cards entries={items} />
      )}
      {error && (
        <p role="alert" className="text-[13px] text-th-error">
          {error}
        </p>
      )}
      {page?.next && (
        <button
          className={quietButton}
          disabled={loading}
          onClick={() => void showMore()}
        >
          {loading ? "Loading…" : "Show more"}
        </button>
      )}
    </div>
  );
}
