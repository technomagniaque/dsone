import { atom } from "jotai";
import type { CatalogConnection } from "../api/spotifyCatalog";

/** null until the backend has answered. */
export const catalogConnectionAtom = atom<CatalogConnection | null>(null);

export type LibraryTab = "playlist" | "track" | "album" | "artist";

/** Kept outside the page so that "back" finds the same list. */
export const catalogTabAtom = atom<LibraryTab>("playlist");
export const catalogQueryAtom = atom("");

/** What is known of the user's library, by URI. Emptied with the account. */
export const catalogSavedAtom = atom<Readonly<Record<string, boolean>>>({});
