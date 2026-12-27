import type { createStore } from "jotai";
import { deezerPlaylistPlayedAtAtom } from "../atoms/deezer";
import type { SortOrder } from "../atoms/favorites";
import { contextSourceAtom, playbackSourceAtom } from "../atoms/playback";
import type { Playlist, Track } from "../types";
import { isDeezer } from "./provider";

type JotaiStore = ReturnType<typeof createStore>;

const DATE = /^(\d{4})-(\d\d)-(\d\d)(?:[ T](\d\d):(\d\d):(\d\d)(?:\.\d+)?Z?)?$/;

/** Deezer sends "2024-01-02 03:04:05" or the ISO form. The first one is not
 *  left to `Date.parse`, which reads it differently from engine to engine. */
export function parseDeezerDate(value: string | undefined): number | null {
  const parts = value?.match(DATE);
  if (!parts) return null;
  const [y, mo, d, h, mi, s] = parts.slice(1).map((n) => Number(n ?? 0));
  const time = Date.UTC(y, mo - 1, d, h, mi, s);
  // "0000-00-00" and 31 February roll over to another day.
  const date = new Date(time);
  return time > 0 && date.getUTCMonth() === mo - 1 && date.getUTCDate() === d
    ? time
    : null;
}

const byTitle = new Intl.Collator(undefined, { numeric: true });

/** Sorted copy. Playlists without a date go last, by name, in both directions. */
export function sortDeezerPlaylists(
  playlists: Playlist[],
  { order, direction }: SortOrder,
  playedAt: Record<string, number>,
): Playlist[] {
  const sign = direction === "ASC" ? 1 : -1;
  const byName = (a: Playlist, b: Playlist) =>
    byTitle.compare(a.title, b.title);
  if (order === "NAME")
    return [...playlists].sort((a, b) => sign * byName(a, b));

  const dateOf = (p: Playlist) => {
    if (order !== "LAST_PLAYED") return parseDeezerDate(p.lastUpdated);
    const at = playedAt[p.uuid];
    return Number.isFinite(at) ? at : null;
  };
  return playlists
    .map((playlist) => ({ playlist, date: dateOf(playlist) }))
    .sort((a, b) => {
      if (a.date !== null && b.date !== null && a.date !== b.date)
        return sign * (a.date - b.date);
      if ((a.date === null) !== (b.date === null))
        return a.date === null ? 1 : -1;
      return byName(a.playlist, b.playlist);
    })
    .map(({ playlist }) => playlist);
}

/** Called when a track starts: dates the Deezer playlist it is played from.
 *  A track queued by hand from elsewhere leaves the credit to the playlist
 *  it interrupts. */
export function recordDeezerPlaylistPlay(
  store: JotaiStore,
  track: Track,
  now = Date.now(),
) {
  const source = store.get(contextSourceAtom) ?? store.get(playbackSourceAtom);
  if (source?.type !== "deezer-playlist" || !isDeezer(track)) return;
  store.set(deezerPlaylistPlayedAtAtom, (prev) => ({
    ...prev,
    [String(source.id)]: now,
  }));
}
