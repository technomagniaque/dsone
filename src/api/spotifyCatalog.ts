import { invoke } from "@tauri-apps/api/core";

export type CatalogKind = "track" | "album" | "artist" | "playlist";

export interface CatalogRef {
  id: string;
  name: string;
}

/** A track, episode, album, artist or playlist of Spotify's catalogue. Its ids
 *  are text and never enter a TIDAL or Deezer type: only `uri` is played. */
export interface CatalogEntry {
  uri: string;
  id: string;
  kind: string;
  name: string;
  artists: CatalogRef[];
  album: CatalogRef | null;
  cover: string | null;
  /** The same thing on open.spotify.com; empty for a local file. */
  link: string;
  durationMs: number;
  explicit: boolean;
  playable: boolean;
  owner: string | null;
  total: number | null;
  year: string | null;
}

export interface CatalogPage {
  items: CatalogEntry[];
  total: number;
  /** Handed back to get the next page; null at the end. */
  next: string | null;
}

export interface CatalogCollection {
  entry: CatalogEntry;
  /** null: Spotify does not share the contents. It still plays. */
  tracks: CatalogPage | null;
}

export interface CatalogConnection {
  connected: boolean;
  clientId: string;
  consentNeeded: boolean;
  redirectUri: string;
}

type Cursor = string | null;
export type CollectionKind = "album" | "playlist";

export const catalogConnection = () =>
  invoke<CatalogConnection>("spotify_catalog_connection");
/** Resolves once the user has answered in the browser. */
export const catalogConnect = (clientId: string) =>
  invoke<CatalogConnection>("spotify_catalog_connect", { clientId });
export const catalogCancel = () => invoke<void>("spotify_catalog_cancel");
export const catalogDisconnect = () =>
  invoke<CatalogConnection>("spotify_catalog_disconnect");
/** One page per kind, in the same order. */
export const catalogSearch = (
  query: string,
  kinds: CatalogKind[],
  cursor: Cursor = null,
) => invoke<CatalogPage[]>("spotify_catalog_search", { query, kinds, cursor });
export const catalogCollection = (kind: CollectionKind, id: string) =>
  invoke<CatalogCollection>("spotify_catalog_collection", { kind, id });
export const catalogTracks = (
  kind: CollectionKind,
  id: string,
  cursor: Cursor,
) => invoke<CatalogPage>("spotify_catalog_tracks", { kind, id, cursor });
export const catalogArtist = (id: string) =>
  invoke<CatalogEntry>("spotify_catalog_artist", { id });
export const catalogArtistAlbums = (id: string, cursor: Cursor) =>
  invoke<CatalogPage>("spotify_catalog_artist_albums", { id, cursor });
export const catalogSaved = (kind: CatalogKind, cursor: Cursor) =>
  invoke<CatalogPage>("spotify_catalog_saved", { kind, cursor });
export const catalogContains = (uris: string[]) =>
  invoke<boolean[]>("spotify_catalog_contains", { uris });
export const catalogSetSaved = (uri: string, saved: boolean) =>
  invoke<void>("spotify_catalog_set_saved", { uri, saved });

/** The backend's `kind`, to tell "connect again" from the rest. */
export const catalogErrorKind = (err: unknown): string | null =>
  typeof err === "object" && err !== null && "kind" in err
    ? String((err as { kind: unknown }).kind)
    : null;
