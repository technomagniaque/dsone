import type { Provider } from "../types";

type WithProvider = { provider?: Provider } | null | undefined;

/** Name shown to the user. A `Record` on purpose: adding a service to
 *  `Provider` stops the build here, and everywhere a branch is missing. */
export const PROVIDER_LABELS: Record<Provider, string> = {
  tidal: "TIDAL",
  deezer: "Deezer",
  spotify: "Spotify",
};

/** Every service this build knows, in display order. */
export const PROVIDERS = Object.keys(PROVIDER_LABELS) as Provider[];

/** Service an item (track, album, playlist, artist, view) belongs to. Items
 *  saved before Deezer existed carry no tag: they are TIDAL's. */
export const providerOf = (item: WithProvider): Provider =>
  item?.provider ?? "tidal";

/** False for an item tagged with a service this build does not know, as a
 *  queue saved by a newer version may hold. */
export const hasKnownProvider = (item: WithProvider): boolean =>
  PROVIDERS.includes(providerOf(item));

/** Runs the branch of the service `item` comes from. Every service needs its
 *  own branch: there is no "otherwise TIDAL", so an id is never looked up in
 *  the wrong catalogue. */
export function matchProvider<T>(
  item: WithProvider,
  branches: Record<Provider, () => T>,
): T {
  if (!hasKnownProvider(item)) {
    throw new Error(`Unknown music service: ${providerOf(item)}`);
  }
  return branches[providerOf(item)]();
}

/** True when an item comes from Deezer. Only for what Deezer alone does; to
 *  choose between services, use `matchProvider`. */
export const isDeezer = (item: WithProvider): boolean =>
  providerOf(item) === "deezer";

/** True when an item comes from TIDAL. Only for what TIDAL alone does. */
export const isTidal = (item: WithProvider): boolean =>
  providerOf(item) === "tidal";

/** True when an item comes from Spotify. Only for what Spotify alone does. */
export const isSpotify = (item: WithProvider): boolean =>
  providerOf(item) === "spotify";

/** Services with a catalogue search in dsone. */
export type SearchProvider = Exclude<Provider, "spotify">;
export const SEARCH_PROVIDERS: SearchProvider[] = ["tidal", "deezer"];

/** Soloist plays Spotify and keeps its queue: a Spotify track never goes
 *  through the commands of dsone's own queue. */
const notQueued = (): never => {
  throw new Error("Spotify tracks are played by Soloist, not from this queue");
};

/** Backend command that starts playback of `track` right now. */
export const playCommandFor = (track: WithProvider) =>
  matchProvider<"play_tidal_track" | "play_deezer_track">(track, {
    tidal: () => "play_tidal_track",
    deezer: () => "play_deezer_track",
    spotify: notQueued,
  });

/** Backend command that arms `track` as the gapless next track. */
export const nextTrackCommandFor = (track: WithProvider) =>
  matchProvider<"set_next_track" | "set_next_deezer_track">(track, {
    tidal: () => "set_next_track",
    deezer: () => "set_next_deezer_track",
    spotify: notQueued,
  });

/** Same catalogue entry: ids of different services live in overlapping spaces,
 *  so an id match alone is not enough. */
export const isSameTrack = (
  a: ({ id: number } & { provider?: Provider }) | null | undefined,
  b: ({ id: number } & { provider?: Provider }) | null | undefined,
): boolean => !!a && !!b && a.id === b.id && providerOf(a) === providerOf(b);

/** Which service a search runs against, given who is signed in. */
export function resolveSearchProvider(
  requested: Provider | null | undefined,
  tidalSignedIn: boolean,
  deezerSignedIn: boolean,
): SearchProvider {
  if (!deezerSignedIn) return "tidal";
  if (!tidalSignedIn) return "deezer";
  // The saved pick may name a service only a newer version can search.
  return SEARCH_PROVIDERS.find((p) => p === requested) ?? "tidal";
}
