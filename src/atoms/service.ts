import { atom } from "jotai";
import { atomWithStorage } from "jotai/utils";
import { PROVIDERS } from "../lib/provider";
import { viewService } from "../lib/serviceViews";
import type { AppView, Provider } from "../types";
import { isAuthenticatedAtom } from "./auth";
import { deezerUserAtom } from "./deezer";
import { currentViewAtom } from "./navigation";
import { spotifyStateAtom } from "./spotify";

/** Services this machine can use, signed in or not. */
export const availableServicesAtom = atom((get) =>
  PROVIDERS.filter((s) => s !== "spotify" || get(spotifyStateAtom).supported),
);

/** Services ready to browse and play from. Not Spotify's `enabled`: it is true
 *  before Spotify was ever set up. */
export const connectedServicesAtom = atom((get) => {
  const { enabled, phase } = get(spotifyStateAtom);
  const connected: Record<Provider, boolean> = {
    tidal: get(isAuthenticatedAtom),
    deezer: get(deezerUserAtom) !== null,
    spotify: enabled && phase !== "missing" && phase !== "needsKey",
  };
  return get(availableServicesAtom).filter((s) => connected[s]);
});

/** The service shown last. Kept across launches. */
export const lastServiceAtom = atomWithStorage<Provider | null>(
  "sone.service.v1",
  null,
  undefined,
  { getOnInit: true },
);

/** The page left open in each service. */
export const lastViewsAtom = atom<Partial<Record<Provider, AppView>>>({});

/** The service being browsed: that of the page shown. It says nothing about
 *  the one that plays. */
export const currentServiceAtom = atom<Provider>((get) => {
  const shown = viewService(get(currentViewAtom));
  if (shown) return shown;
  const connected = get(connectedServicesAtom);
  const last = get(lastServiceAtom);
  return connected.find((s) => s === last) ?? connected[0] ?? "tidal";
});
