import type { Provider } from "../types";

const MAX_HISTORY = 10;
/** The list every service shared before each had its own. */
const SHARED_KEY = "sone.search-history";
const keyOf = (service: Provider) => `sone.svc.${service}.search-history`;

function read(key: string): string[] | null {
  try {
    const parsed: unknown = JSON.parse(localStorage.getItem(key) ?? "null");
    return Array.isArray(parsed)
      ? parsed
          .filter((s): s is string => typeof s === "string")
          .slice(0, MAX_HISTORY)
      : null;
  } catch {
    return null;
  }
}

/** Past searches on `service`. Nothing says which service an entry of the old
 *  shared list was for, so each service starts from a copy of it. */
export const loadSearchHistory = (service: Provider): string[] =>
  read(keyOf(service)) ?? read(SHARED_KEY) ?? [];

export function saveSearchHistory(service: Provider, history: string[]): void {
  try {
    localStorage.setItem(
      keyOf(service),
      JSON.stringify(history.slice(0, MAX_HISTORY)),
    );
  } catch (err) {
    console.error("Failed to save the search history:", err);
  }
}
