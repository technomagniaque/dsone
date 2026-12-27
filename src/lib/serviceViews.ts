import type { AppView, Provider } from "../types";
import { providerOf } from "./provider";

/** Service a page belongs to; null for a home page that names none. */
export function viewService(view: AppView): Provider | null {
  switch (view.type) {
    case "home":
      return view.provider ?? null;
    case "album":
    case "playlist":
    case "artist":
    case "search":
      return providerOf(view);
    case "deezerHome":
    case "deezerFavorites":
    case "deezerFlow":
      return "deezer";
    case "spotify":
      return "spotify";
    default:
      return "tidal";
  }
}

const HOME_VIEWS: Record<Provider, AppView> = {
  tidal: { type: "home", provider: "tidal" },
  deezer: { type: "deezerHome" },
  spotify: { type: "spotify" },
};

export const homeView = (service: Provider): AppView => HOME_VIEWS[service];
